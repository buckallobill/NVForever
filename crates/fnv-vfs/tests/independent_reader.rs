use fnv_bsa::{encode_block, flags, write_archive, Archive, WriteFile, WriteFolder};
use fnv_vfs::Vfs;
use std::fs;
use std::io::{Seek, SeekFrom, Write};

// Each file record is a hash, size and data offset (docs/spec-notes/bsa.md).
const RECORD_SIZE: usize = 16;

#[test]
fn independent_reader_uses_mounted_records_after_an_in_place_directory_swap() {
    let dir = std::env::temp_dir().join(format!("nvf-vfs-directory-swap-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Menus.bsa");
    let first = b"<first/>";
    let second = b"<second/>";
    let files = [("a.xml", first.as_slice()), ("b.xml", second.as_slice())]
        .into_iter()
        .map(|(name, bytes)| WriteFile {
            name: name.as_bytes().to_vec(),
            size_flag_bits: 0,
            data: encode_block(bytes, true, Some(name.as_bytes())),
        })
        .collect();
    let mut bsa = Vec::new();
    let archive_flags =
        flags::DIR_NAMES | flags::FILE_NAMES | flags::COMPRESSED_DEFAULT | flags::EMBED_FILE_NAMES;
    write_archive(
        &mut bsa,
        archive_flags,
        0,
        0,
        &[WriteFolder {
            name: b"menus".to_vec(),
            files,
        }],
    )
    .unwrap();
    fs::write(&path, &bsa).unwrap();

    let names = ["Menus.bsa".to_owned()];
    let vfs = Vfs::open(&dir, &names).unwrap();
    let menu = "menus/a.xml";
    assert_eq!(vfs.independent_reader().read(menu).unwrap().unwrap(), first);

    let layout = Archive::open(&path).unwrap();
    let folder = &layout.folders[0];
    let block_start = (folder.offset - layout.header.total_file_name_length) as usize;
    let records_start = block_start + 1 + usize::from(bsa[block_start]);
    let records = &bsa[records_start..records_start + 2 * RECORD_SIZE];
    // Rewrite only the two file records. The names, payloads and file identity stay put.
    let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(records_start as u64)).unwrap();
    file.write_all(&records[RECORD_SIZE..]).unwrap();
    file.write_all(&records[..RECORD_SIZE]).unwrap();
    drop(file);
    drop(layout);

    let remounted = Vfs::open(&dir, &names).unwrap();
    assert_eq!(remounted.read(menu).unwrap().unwrap(), second);
    let foreground = vfs.read(menu).unwrap().unwrap();
    assert_eq!(foreground, first);
    let worker = vfs.independent_reader().read(menu).unwrap().unwrap();
    drop((remounted, vfs));
    fs::remove_file(&path).unwrap();
    fs::remove_dir(&dir).unwrap();
    assert_eq!(
        worker, foreground,
        "the worker must use the originally mounted record"
    );
}
