use super::*;
use std::cell::RefCell;
use std::net::TcpListener;
use std::os::windows::io::RawHandle;

#[derive(Debug, PartialEq)]
struct NativeOpen {
    parent: RawHandle,
    handle: RawHandle,
    disposition: u32,
    information: usize,
}

thread_local! {
    static NATIVE_OPENS: RefCell<Option<Vec<NativeOpen>>> = const { RefCell::new(None) };
}

pub(super) fn record_native_open(parent: RawHandle, handle: RawHandle, disposition: u32, information: usize) {
    NATIVE_OPENS.with_borrow_mut(|opens| {
        if let Some(opens) = opens {
            opens.push(NativeOpen { parent, handle, disposition, information });
        }
    });
}

const TEST_PINS: [Pin; 2] = [
    Pin { name: "loader.dll", size: 3, hash: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad" },
    Pin { name: "effect.dll", size: 3, hash: "cb8379ac2098aa165029e3938a51da0bcecfc008fd6795f401178647f96c5b34" },
];

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scratch() -> Scratch {
    let temp = std::env::temp_dir();
    loop {
        let path = temp.join(staging_name());
        match fs::create_dir(&path) {
            Ok(()) => return Scratch(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => panic!("could not create scratch directory: {e}"),
        }
    }
}

fn bytes(pin: Pin) -> &'static [u8] {
    if pin.name == TEST_PINS[0].name { b"abc" } else { b"def" }
}

#[test]
fn pins_are_the_two_vulkan_files() {
    assert_eq!(PINS.map(|p| (p.name, p.size)), [(LOADER_NAME, 39_184), ("amd_fidelityfx_upscaler_vk.dll", 36_135_696)]);
    for pin in PINS {
        assert_eq!(crate::parse_sha256(pin.hash).map(|h| fnv_util::sha256::to_hex(&h)).as_deref(), Some(pin.hash));
    }
    assert!(SOURCE.ends_with("/v2.4.0/Kits/FidelityFX/signedbin/"));
}

#[test]
fn exact_size_and_hash_are_required() {
    let pin = TEST_PINS[0];
    for (input, error) in [(&b"ab"[..], "size"), (b"abcd", "size"), (b"Abc", "SHA-256")] {
        assert!(copy_pinned(input, io::sink(), pin).unwrap_err().to_string().contains(error));
    }
    copy_pinned(&b"abc"[..], io::sink(), pin).unwrap();
}

#[test]
fn commit_is_all_or_nothing_and_preserves_existing_destination() {
    let scratch = scratch();
    let target = scratch.0.join(FOLDER_NAME);
    let get = |file: &mut File, pin| {
        assert!(!target.exists());
        file.write_all(bytes(pin))
    };
    let reject_effect = |path: &Path, _: &File| {
        if path.ends_with(TEST_PINS[1].name) { Err("signature rejected".into()) } else { Ok(()) }
    };
    assert!(install(&scratch.0, TEST_PINS, get, reject_effect).is_err());
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 0);

    install(&scratch.0, TEST_PINS, get, |_, _| Ok(())).unwrap();
    install(&scratch.0, TEST_PINS, |_, _| panic!("already installed"), |_, _| Ok(())).unwrap();
    fs::write(target.join(TEST_PINS[1].name), b"bad").unwrap();
    assert!(install(&scratch.0, TEST_PINS, |_, _| panic!("existing destination"), |_, _| Ok(())).is_err());
    assert_eq!(fs::read(target.join(TEST_PINS[1].name)).unwrap(), b"bad");
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
}

#[test]
fn junctions_are_refused_before_read_or_install() {
    let scratch = scratch();
    let elsewhere = scratch.0.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let target = scratch.0.join(FOLDER_NAME);
    let status = std::process::Command::new("cmd.exe").args(["/D", "/C", "mklink", "/J"]).arg(&target).arg(&elsewhere).output().unwrap();
    assert!(status.status.success(), "{status:?}");
    assert!(Bundle::open(&scratch.0.join("nvforever.exe")).err().unwrap().to_string().contains("reparse"));
    assert!(install(&scratch.0, TEST_PINS, |_, _| panic!("junction destination"), |_, _| Ok(())).is_err());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[test]
fn an_ancestor_junction_is_refused_before_read_or_install() {
    let scratch = scratch();
    let elsewhere = scratch.0.join("elsewhere");
    fs::create_dir_all(elsewhere.join("program")).unwrap();
    let junction = scratch.0.join("ancestor");
    let output = std::process::Command::new("cmd.exe").args(["/D", "/C", "mklink", "/J"]).arg(&junction).arg(&elsewhere).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let program = junction.join("program");
    assert!(Bundle::open(&program.join("nvforever.exe")).err().unwrap().to_string().contains("reparse"));
    let error = install(&program, TEST_PINS, |_, _| panic!("junction ancestor"), |_, _| Ok(())).unwrap_err();
    assert!(error.to_string().contains("reparse"));
    assert_eq!(fs::read_dir(elsewhere.join("program")).unwrap().count(), 0);
}

#[test]
fn both_dot_local_redirection_forms_are_refused() {
    let scratch = scratch();
    let exe = scratch.0.join("nvforever.exe");
    let local = scratch.0.join("nvforever.exe.local");
    fs::write(&exe, b"").unwrap();
    fs::create_dir(scratch.0.join(FOLDER_NAME)).unwrap();
    check_executable_redirection(&exe).unwrap();
    fs::write(&local, b"").unwrap();
    assert!(Bundle::open(&exe).err().unwrap().to_string().contains("redirection"));
    fs::remove_file(&local).unwrap();
    fs::create_dir(&local).unwrap();
    assert!(Bundle::open(&exe).err().unwrap().to_string().contains("redirection"));
}

#[test]
fn staging_creation_owns_the_new_directory_and_refuses_occupied_names() {
    let scratch = scratch();
    let program = open_directory(&scratch.0, GENERIC_READ).unwrap();
    let name = "stage";
    let path = scratch.0.join(name);
    NATIVE_OPENS.with_borrow_mut(|opens| *opens = Some(Vec::new()));
    let stage = Staging::create_named(&scratch.0, &program, name);
    let opens = NATIVE_OPENS.with_borrow_mut(Option::take).unwrap();
    let stage = stage.unwrap();
    // [documented: Microsoft Learn, NtCreateFile (winternl.h), IoStatusBlock, and
    // windows-sys 0.61.2, Win32::System::WindowsProgramming::FILE_CREATED].
    const FILE_CREATED: usize = 2;
    assert_eq!(
        opens,
        [NativeOpen {
            parent: program.as_raw_handle(),
            handle: stage.directory.as_raw_handle(),
            disposition: FILE_CREATE,
            information: FILE_CREATED,
        }],
        "staging must retain the handle from the single native directory creation",
    );
    check_directory_path(&stage.directory, &path).unwrap();
    assert!(fs::rename(&path, scratch.0.join("moved")).is_err());
    drop(stage);
    assert!(!path.exists());

    fs::create_dir(&path).unwrap();
    fs::write(path.join("sentinel"), b"existing directory").unwrap();
    let error = Staging::create_named(&scratch.0, &program, name).err().unwrap();
    assert_eq!(error.raw_os_error(), Some(ERROR_ALREADY_EXISTS as i32));
    assert_eq!(fs::read(path.join("sentinel")).unwrap(), b"existing directory");

    let junction = scratch.0.join("junction");
    let output = std::process::Command::new("cmd.exe").args(["/D", "/C", "mklink", "/J"]).arg(&junction).arg(&path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(Staging::create_named(&scratch.0, &program, "junction").is_err());
    assert_ne!(fs::symlink_metadata(&junction).unwrap().file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT, 0);
    assert_eq!(fs::read(path.join("sentinel")).unwrap(), b"existing directory");
}

#[test]
fn open_staging_directory_cannot_be_replaced_and_publication_checks_file_identity() {
    let scratch = scratch();
    let program = open_directory(&scratch.0, GENERIC_READ).unwrap();
    let mut stage = Staging::create(&scratch.0, &program).unwrap();
    for pin in TEST_PINS {
        stage.create_file(pin).unwrap().write_all(bytes(pin)).unwrap();
    }
    let destination = scratch.0.join(FOLDER_NAME);
    let checked = checked_files(&stage.path, TEST_PINS, |_, _| Ok(())).unwrap();
    assert!(fs::rename(&stage.path, scratch.0.join("replacement")).is_err());
    assert!(fs::write(stage.path.join(TEST_PINS[0].name), b"bad").is_err());
    assert!(checked[0].matches(&stage.path.join(TEST_PINS[0].name)).unwrap());
    let lookalike = scratch.0.join(TEST_PINS[0].name);
    fs::write(&lookalike, bytes(TEST_PINS[0])).unwrap();
    assert!(!checked[0].matches(&lookalike).unwrap());
    let ids = checked.map(|file| file.id);
    let replaced = stage.path.join(TEST_PINS[0].name);
    fs::rename(&replaced, scratch.0.join("original")).unwrap();
    fs::write(&replaced, bytes(TEST_PINS[0])).unwrap();
    stage.rename_to(&destination).unwrap();
    let error = confirm_publication(&stage, TEST_PINS, ids, |_, _| Ok(())).unwrap_err();
    assert!(error.to_string().contains("changed identity"));
}

#[test]
fn a_failed_publication_rolls_back_before_retry_and_preserves_a_concurrent_install() {
    let scratch = scratch();
    let destination = scratch.0.join(FOLDER_NAME);
    let download = |file: &mut File, pin| file.write_all(bytes(pin));
    let deny_after_rename = |name: &Path, _: &File| {
        if name.parent() == Some(&destination) { Err("post-rename verification refused".into()) } else { Ok(()) }
    };
    let error = install(&scratch.0, TEST_PINS, download, deny_after_rename).unwrap_err();
    assert!(error.to_string().contains("post-rename verification refused"));
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 0);

    install(&scratch.0, TEST_PINS, download, |_, _| Ok(())).unwrap();
    let installed_id = file_identity(&open_shared_read(&destination.join(TEST_PINS[0].name)).unwrap()).unwrap();
    install(&scratch.0, TEST_PINS, |_, _| panic!("already installed"), |_, _| Ok(())).unwrap();
    assert!(file_identity(&open_shared_read(&destination.join(TEST_PINS[0].name)).unwrap()).unwrap() == installed_id);

    // Win the destination name after the other installer has already started staging.
    let other = scratch.0.join("other");
    fs::create_dir(&other).unwrap();
    let target = other.join(FOLDER_NAME);
    let concurrent = std::cell::OnceCell::new();
    install(&other, TEST_PINS, |file, pin| {
        concurrent.get_or_init(|| {
            fs::create_dir(&target).unwrap();
            for pin in TEST_PINS {
                fs::write(target.join(pin.name), bytes(pin)).unwrap();
            }
            file_identity(&open_shared_read(&target.join(TEST_PINS[0].name)).unwrap()).unwrap()
        });
        download(file, pin)
    }, |_, _| Ok(())).unwrap();
    assert!(file_identity(&open_shared_read(&target.join(TEST_PINS[0].name)).unwrap()).unwrap() == *concurrent.get().unwrap());
    assert_eq!(fs::read_dir(&other).unwrap().count(), 1);
}

#[test]
fn blocked_rollback_reports_both_errors_and_retry_preserves_the_destination() {
    let scratch = scratch();
    let destination = scratch.0.join(FOLDER_NAME);
    let loader = destination.join(TEST_PINS[0].name);
    let download = |file: &mut File, pin| file.write_all(bytes(pin));
    let blocker = std::cell::OnceCell::new();
    let error = install(&scratch.0, TEST_PINS, download, |path, _| {
        if path == loader {
            blocker.get_or_init(|| open_shared_read(path).unwrap());
            Err("post-rename verification refused".into())
        } else {
            Ok(())
        }
    }).unwrap_err().to_string();
    assert!(error.contains("post-rename verification refused"), "{error}");
    assert!(error.contains("rollback rename failed"), "{error}");

    let installed_id = file_identity(blocker.get().unwrap()).unwrap();
    let retry = || {
        let error = install(&scratch.0, TEST_PINS, |_, _| panic!("must preserve the existing folder"), |_, _| Ok(())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(file_identity(&open_shared_read(&loader).unwrap()).unwrap() == installed_id);
        assert_eq!(fs::read(&loader).unwrap(), bytes(TEST_PINS[0]));
    };
    retry();
    drop(blocker);
    retry();

    fs::remove_dir_all(&destination).unwrap();
    install(&scratch.0, TEST_PINS, download, |_, _| Ok(())).unwrap();
    install(&scratch.0, TEST_PINS, |_, _| panic!("already installed"), |_, _| Ok(())).unwrap();
    assert_eq!(fs::read(destination.join(TEST_PINS[1].name)).unwrap(), bytes(TEST_PINS[1]));
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
}

#[test]
fn staging_refuses_a_changed_parent_and_cleanup_preserves_a_replacement_child() {
    let scratch = scratch();
    let program = open_directory(&scratch.0, GENERIC_READ).unwrap();
    let mut stage = Staging::create(&scratch.0, &program).unwrap();
    let original = stage.path.clone();
    let replacement = scratch.0.join("replacement");
    fs::create_dir(&replacement).unwrap();
    stage.path = replacement.clone();
    let error = stage.create_file(TEST_PINS[0]).unwrap_err();
    assert!(error.to_string().contains("changed identity"));
    assert_eq!(fs::read_dir(&replacement).unwrap().count(), 0);
    stage.path = original.clone();
    let pin = TEST_PINS[0];
    stage.create_file(pin).unwrap().write_all(bytes(pin)).unwrap();
    let child = original.join(pin.name);
    fs::rename(&child, scratch.0.join("original")).unwrap();
    fs::write(&child, b"replacement").unwrap();
    drop(stage);
    assert_eq!(fs::read(child).unwrap(), b"replacement");
}

#[test]
fn mock_http_fetches_only_a_valid_body_and_refuses_redirects() {
    for (response, expected) in [
        ("200 OK\r\nContent-Length: 3\r\n\r\nabc", None),
        ("200 OK\r\nContent-Length: 3\r\n\r\nbad", Some("SHA-256")),
        ("200 OK\r\nContent-Length: 4\r\n\r\nabcd", Some("size")),
        ("302 Found\r\nLocation: http://127.0.0.1:1/other\r\nContent-Length: 0\r\n\r\n", Some("HTTP 302")),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/loader.dll", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            assert!(request.starts_with(b"GET /loader.dll HTTP/1.1\r\n"));
            stream.write_all(format!("HTTP/1.1 {response}").as_bytes()).unwrap();
        });
        let scratch = scratch();
        let path = scratch.0.join("download");
        let mut file = File::create(&path).unwrap();
        let agent = ureq::Agent::config_builder().proxy(None).max_redirects(0).build().into();
        let result = fetch(&agent, &url, &mut file, TEST_PINS[0]);
        drop(file);
        server.join().unwrap();
        if let Some(error) = expected {
            assert!(result.unwrap_err().to_string().contains(error));
        } else {
            assert_eq!(fs::read(path).unwrap(), b"abc");
        }
    }
}
