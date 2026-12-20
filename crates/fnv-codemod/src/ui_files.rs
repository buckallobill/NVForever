use crate::files::read_bounded_handle;
use anyhow::{ensure, Result};
use fnv_vfs::anchored::AnchoredDir;
use std::{ffi::OsStr, io, path::Path};

pub const MAX_UI_XML_FILES: usize = 32;
pub const MAX_UI_XML_FILE_BYTES: usize = 256 * 1024;
const MAX_UI_DIRECTORY_ENTRIES: usize = 512;

#[derive(Debug)]
pub struct UiXml {
    pub name: String,
    pub text: String,
}

pub(crate) fn read(anchor: &AnchoredDir) -> Result<Vec<UiXml>> {
    let dir = match anchor.walk(&[OsStr::new("ui")], false) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    let mut names = Vec::new();
    let mut entries = 0;
    dir.visit_entries(|name, is_dir| {
        entries += 1;
        if entries > MAX_UI_DIRECTORY_ENTRIES || names.len() > MAX_UI_XML_FILES {
            return Err(io::Error::other(
                "code-mod UI directory exceeds its entry limit",
            ));
        }
        if !is_dir
            && Path::new(&name)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
        {
            names.push(name);
        }
        Ok(())
    })?;
    ensure!(
        names.len() <= MAX_UI_XML_FILES,
        "too many code-mod UI XML files"
    );
    names.sort();
    names
        .into_iter()
        .map(|name| {
            let (file, meta) = dir.open_file(&name, true)?;
            let bytes = read_bounded_handle(file, meta, MAX_UI_XML_FILE_BYTES)?;
            let name = name
                .into_string()
                .map_err(|_| anyhow::anyhow!("UI XML name is not UTF-8"))?;
            Ok(UiXml {
                name,
                text: String::from_utf8(bytes)?,
            })
        })
        .collect()
}
