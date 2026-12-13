use super::*;

#[test]
fn script_host_check_list_and_package() {
    const EXAMPLE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/codemods/hello-script"
    );
    let folder = Path::new(EXAMPLE);
    let checked = run(Cmd::Check {
        folder: folder.into(),
    })
    .unwrap();
    assert_eq!(checked["runtime"], "script-host");
    assert_eq!(checked["scripts"], json!(["main.lua"]));
    assert_eq!(
        checked["script_permissions"],
        json!(["events", "save", "script.functions"])
    );
    assert!(checked["exports"]
        .as_array()
        .unwrap()
        .contains(&json!("on-event")));

    let temp = tempfile::tempdir().unwrap();
    let listed = run(Cmd::List {
        home: HomeArg {
            home: Some(temp.path().into()),
        },
        data_dir: None,
        codemod: Some(folder.into()),
        no_codemods: false,
    })
    .unwrap();
    assert_eq!(listed["runtimes"]["hello-script"], "script-host");
    assert_eq!(listed["load_order"], json!(["hello-script"]));

    let zip = temp.path().join("hello-script.zip");
    run(Cmd::Package {
        folder: folder.into(),
        out: Some(zip.clone()),
    })
    .unwrap();
    let archive = zip::ZipArchive::new(std::fs::File::open(zip).unwrap()).unwrap();
    assert_eq!(
        archive
            .file_names()
            .map(|s| s.unwrap().into_owned())
            .collect::<Vec<_>>(),
        [
            "NVForever/CodeMods/hello-script/codemod.toml",
            "NVForever/CodeMods/hello-script/main.lua",
        ]
    );
}

#[test]
fn v02_lua_and_wasm_check_list_and_package() {
    let temp = tempfile::tempdir().unwrap();

    // 0.2 Lua package with a 0.2 capability token and mod_scope usage.
    let lua_dir = temp.path().join("lua-v02");
    std::fs::create_dir_all(&lua_dir).unwrap();
    std::fs::write(
        lua_dir.join("codemod.toml"),
        r#"id = "lua-v02"
name = "Lua 0.2"
version = "0.2.0"
api = "0.2"
runtime = "script-host"
scripts = ["main.lua"]
authors = ["Test"]
license = "MIT"
description = "API 0.2 Lua test package"
permissions = ["save"]
function-prefix = "LuaV02_"
"#,
    )
    .unwrap();
    std::fs::write(
        lua_dir.join("main.lua"),
        "function on_init() mod_scope.clear_layer('storm') end\n",
    )
    .unwrap();

    let checked = run(Cmd::Check {
        folder: lua_dir.clone(),
    })
    .unwrap();
    assert_eq!(checked["api"], "0.2");
    assert_eq!(checked["runtime"], "script-host");
    assert_eq!(checked["scripts"], json!(["main.lua"]));
    assert!(checked["imports"]
        .as_array()
        .unwrap()
        .contains(&json!("nvforever:api/mod-scope@0.2.0")));

    let lua_zip = temp.path().join("lua-v02.zip");
    run(Cmd::Package {
        folder: lua_dir.clone(),
        out: Some(lua_zip.clone()),
    })
    .unwrap();
    let archive = zip::ZipArchive::new(std::fs::File::open(lua_zip).unwrap()).unwrap();
    assert_eq!(
        archive
            .file_names()
            .map(|s| s.unwrap().into_owned())
            .collect::<Vec<_>>(),
        [
            "NVForever/CodeMods/lua-v02/codemod.toml",
            "NVForever/CodeMods/lua-v02/main.lua",
        ]
    );

    // 0.2 Rust Wasm fixture package.
    const FIXTURE_WASM: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../fnv-codemod/tests/fixtures/rust-sdk-v02/scope_fixture.wasm"
    );
    let wasm_dir = temp.path().join("wasm-v02");
    std::fs::create_dir_all(&wasm_dir).unwrap();
    std::fs::copy(FIXTURE_WASM, wasm_dir.join("mod.wasm")).unwrap();
    std::fs::write(
        wasm_dir.join("codemod.toml"),
        r#"id = "wasm-v02"
name = "Wasm 0.2"
version = "0.2.0"
api = "0.2"
component = "mod.wasm"
authors = ["Test"]
license = "MIT"
description = "API 0.2 Wasm test package"
permissions = ["script.functions"]
function-prefix = "WasmV02_"
"#,
    )
    .unwrap();

    let checked = run(Cmd::Check {
        folder: wasm_dir.clone(),
    })
    .unwrap();
    assert_eq!(checked["api"], "0.2");
    assert_eq!(checked["runtime"], "wasm");
    assert!(checked["imports"]
        .as_array()
        .unwrap()
        .contains(&json!("nvforever:api/mod-scope@0.2.0")));

    let listed = run(Cmd::List {
        home: HomeArg {
            home: Some(temp.path().into()),
        },
        data_dir: None,
        codemod: Some(wasm_dir.clone()),
        no_codemods: false,
    })
    .unwrap();
    assert_eq!(listed["runtimes"]["wasm-v02"], "wasm");
    assert_eq!(listed["load_order"], json!(["wasm-v02"]));

    let wasm_zip = temp.path().join("wasm-v02.zip");
    run(Cmd::Package {
        folder: wasm_dir,
        out: Some(wasm_zip.clone()),
    })
    .unwrap();
    let archive = zip::ZipArchive::new(std::fs::File::open(wasm_zip).unwrap()).unwrap();
    assert_eq!(
        archive
            .file_names()
            .map(|s| s.unwrap().into_owned())
            .collect::<Vec<_>>(),
        [
            "NVForever/CodeMods/wasm-v02/codemod.toml",
            "NVForever/CodeMods/wasm-v02/mod.wasm",
        ]
    );
}

#[test]
fn luau_runtime_checks_and_packages_cleanly() {
    let temp = tempfile::tempdir().unwrap();

    for (id, runtime, file, source) in [
        (
            "luau-mod",
            "luau",
            "main.luau",
            "--!strict\nfunction on_init()\n  local _c, _e = mod_scope.clear_layer('storm')\nend\n",
        ),
        (
            "script-host-mod",
            "script-host",
            "main.lua",
            "--!strict\nfunction on_init()\n  local _c, _e = mod_scope.clear_layer('storm')\nend\n",
        ),
    ] {
        let dir = temp.path().join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("codemod.toml"),
            format!(
                "id = \"{id}\"\nname = \"{id}\"\nversion = \"0.2.0\"\napi = \"0.2\"\n\
                 runtime = \"{runtime}\"\nscripts = [\"{file}\"]\nauthors = [\"Test\"]\n\
                 license = \"MIT\"\ndescription = \"Script runtime test\"\n\
                 function-prefix = \"Test_\"\n"
            ),
        )
        .unwrap();
        std::fs::write(dir.join(file), source).unwrap();

        let checked = run(Cmd::Check {
            folder: dir.clone(),
        })
        .unwrap();
        assert_eq!(checked["runtime"], runtime);
        assert_eq!(checked["scripts"], json!([file]));

        let zip_path = temp.path().join(format!("{id}.zip"));
        run(Cmd::Package {
            folder: dir,
            out: Some(zip_path.clone()),
        })
        .unwrap();
        let archive = zip::ZipArchive::new(std::fs::File::open(zip_path).unwrap()).unwrap();
        assert_eq!(
            archive
                .file_names()
                .map(|s| s.unwrap().into_owned())
                .collect::<Vec<_>>(),
            [
                format!("NVForever/CodeMods/{id}/codemod.toml"),
                format!("NVForever/CodeMods/{id}/{file}"),
            ]
        );
    }

    // Scaffolded Luau project declares `script-permissions` and passes `check`.
    scaffold_in(temp.path(), "scaffold-luau", ScaffoldRuntime::Luau).unwrap();
    let scaffold_checked = run(Cmd::Check {
        folder: temp.path().join("scaffold-luau"),
    })
    .unwrap();
    assert_eq!(scaffold_checked["runtime"], "luau");
    assert_eq!(
        scaffold_checked["script_permissions"],
        json!(["events", "script.functions"])
    );

    // Ungranted declared `script-permissions` fails `fnvtool codemod check`.
    let ungranted_dir = temp.path().join("ungranted-luau");
    std::fs::create_dir_all(&ungranted_dir).unwrap();
    std::fs::write(
        ungranted_dir.join("codemod.toml"),
        "id = \"ungranted-luau\"\nname = \"Ungranted\"\nversion = \"0.1.0\"\napi = \"0.1\"\n\
         runtime = \"luau\"\nscripts = [\"main.luau\"]\nauthors = [\"Test\"]\n\
         license = \"MIT\"\ndescription = \"d\"\npermissions = []\n\
         script-permissions = [\"save\"]\nfunction-prefix = \"Ungranted_\"\n",
    )
    .unwrap();
    std::fs::write(ungranted_dir.join("main.luau"), "function on_init() end\n").unwrap();
    let err = run(Cmd::Check {
        folder: ungranted_dir,
    })
    .unwrap_err();
    assert!(
        format!("{err:#}").contains("script declaration requires permission save"),
        "{err:#}"
    );
}
