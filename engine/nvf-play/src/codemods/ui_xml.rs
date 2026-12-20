//! Overlay anchored package fragments on the ordinary UIO source.

use fnv_codemod::UiXml;
use fnv_ui::{
    tree::prefab_path,
    xml::{self, Doc, Node},
    Source,
};
use std::{collections::BTreeMap, sync::Arc};

const PACKAGE_PREFABS: &str = "nvforever-code-mods\\";

pub(crate) struct MenuSource<S> {
    base: S,
    docs: BTreeMap<String, Arc<Doc>>,
    list_path: String,
    list: Vec<u8>,
}

impl<S: Source> MenuSource<S> {
    pub(crate) fn new(base: S, packages: Vec<(&str, Vec<UiXml>)>) -> Self {
        let mut docs = BTreeMap::new();
        let mut rules = String::new();
        for (id, fragments) in packages {
            let prefix = format!("{PACKAGE_PREFABS}{id}\\");
            let mut members = BTreeMap::new();
            for UiXml { name, text } in fragments {
                if valid_filename(&name) {
                    members.entry(name.to_ascii_lowercase()).or_insert(text);
                }
            }
            for (name, text) in &members {
                let mut doc = xml::parse(text);
                scope_includes(&mut doc.nodes, &mut doc.warnings, &prefix, &members);
                let path = format!("{prefix}{name}");
                docs.insert(prefab_path(&path), Arc::new(doc));
                let target = name.strip_suffix(".xml").expect("validated XML member");
                if target
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    rules.push_str(&format!("{path}::{target}\ntrue\n"));
                }
            }
        }
        let mut suffix = 0;
        let list_path = loop {
            let path = format!("uio\\public\\zz-nvforever-code-mods-{suffix}.txt");
            if base.read(&path).is_none() {
                break path;
            }
            suffix += 1;
        };
        Self {
            base,
            docs,
            list_path,
            list: rules.into_bytes(),
        }
    }
}

fn valid_filename(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("xml"))
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn package_path(path: &str) -> bool {
    path.strip_prefix("menus\\prefabs\\")
        .is_some_and(|member| member.starts_with(PACKAGE_PREFABS))
}

/// Every include resolves to a member already admitted by Package::ui_xml.
/// Rewrite the XML nodes before the ordinary loader resolves any include paths.
fn scope_includes(
    nodes: &mut Vec<Node>,
    warnings: &mut Vec<String>,
    prefix: &str,
    members: &BTreeMap<String, String>,
) {
    nodes.retain_mut(|node| {
        let Node::Element(element) = node else {
            return true;
        };
        if !element.is("include") {
            scope_includes(&mut element.children, warnings, prefix, members);
            return true;
        }
        if let Some((_, src)) = element
            .attrs
            .iter_mut()
            .find(|(key, _)| key.eq_ignore_ascii_case("src"))
        {
            let requested = src.trim().replace('/', "\\").to_ascii_lowercase();
            let name = requested.strip_prefix(prefix).unwrap_or(&requested);
            if members.contains_key(name) {
                *src = format!("{prefix}{name}");
                return true;
            }
        }
        warnings.push(format!(
            "line {}: include must name an XML file in the same code-mod UI folder",
            element.line
        ));
        false
    });
}

impl<S: Source> Source for MenuSource<S> {
    fn list(&self, dir: &str) -> Vec<String> {
        let mut list = self.base.list(dir);
        if fnv_vfs::normalize(dir).trim_end_matches('\\') == "uio\\public" {
            list.push(self.list_path.clone());
        }
        list
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        let key = fnv_vfs::normalize(path);
        if key == self.list_path {
            return Some(self.list.clone());
        }
        if package_path(&key) {
            // UIO checks for file presence here. Serve the authorized XML through
            // parsed_doc so a byte read can never expose unsanitized includes.
            return self.docs.contains_key(&key).then(Vec::new);
        }
        self.base.read(path)
    }

    fn parsed_doc(&self, path: &str) -> Option<Arc<Doc>> {
        let key = fnv_vfs::normalize(path);
        if package_path(&key) {
            return self.docs.get(&key).cloned();
        }
        self.base.parsed_doc(path)
    }

    fn allows_uio_prefab_edits(&self, path: &str) -> bool {
        !package_path(&fnv_vfs::normalize(path)) && self.base.allows_uio_prefab_edits(path)
    }

    fn is_loose(&self, path: &str) -> bool {
        let key = fnv_vfs::normalize(path);
        if package_path(&key) {
            return self.docs.contains_key(&key);
        }
        self.base.is_loose(path)
    }

    fn read_archived(&self, path: &str) -> Option<Vec<u8>> {
        if package_path(&fnv_vfs::normalize(path)) {
            return None;
        }
        self.base.read_archived(path)
    }

    fn game_string(&self, name: &str) -> Option<String> {
        self.base.game_string(name)
    }

    fn game_string_is_built_in(&self, name: &str) -> bool {
        self.base.game_string_is_built_in(name)
    }
}
