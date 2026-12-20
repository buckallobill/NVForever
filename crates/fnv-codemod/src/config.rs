use crate::files::read_bounded_handle;
use anyhow::{ensure, Context, Result};
use fnv_vfs::anchored::AnchoredDir;
use std::{collections::BTreeMap, ffi::OsStr, io::ErrorKind, path::Path};

pub const MAX_CONFIG_BYTES: usize = 64 * 1024;
pub const MAX_INI_BYTES: usize = 256 * 1024;
pub const MAX_CONFIG_KEYS: usize = 128;
pub const MAX_CONFIG_KEY_BYTES: usize = 64;
pub const MAX_CONFIG_TEXT_BYTES: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub enum ConfigValue {
    Float(f64),
    Int(i64),
    Bool(bool),
    Text(String),
}

#[derive(Clone, Debug)]
pub struct ConfigKey {
    pub default: ConfigValue,
    pub min: Option<ConfigValue>,
    pub max: Option<ConfigValue>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ConfigSchema {
    pub keys: BTreeMap<String, ConfigKey>,
}

fn valid_value(value: &ConfigValue) -> bool {
    match value {
        ConfigValue::Float(v) => v.is_finite(),
        ConfigValue::Text(s) => s.len() <= MAX_CONFIG_TEXT_BYTES,
        _ => true,
    }
}

fn at_least(value: &ConfigValue, min: &ConfigValue) -> bool {
    match (value, min) {
        (ConfigValue::Float(v), ConfigValue::Float(m)) => v >= m,
        (ConfigValue::Int(v), ConfigValue::Int(m)) => v >= m,
        _ => false,
    }
}

impl ConfigKey {
    fn contains(&self, value: &ConfigValue) -> bool {
        valid_value(value)
            && self.min.as_ref().is_none_or(|min| at_least(value, min))
            && self.max.as_ref().is_none_or(|max| at_least(max, value))
    }

    fn parse_ini(&self, text: &str) -> Option<ConfigValue> {
        let value = match self.default {
            ConfigValue::Float(_) => ConfigValue::Float(text.parse().ok()?),
            ConfigValue::Int(_) => ConfigValue::Int(text.parse().ok()?),
            ConfigValue::Bool(_) => ConfigValue::Bool(match text {
                "true" | "1" => true,
                "false" | "0" => false,
                _ => return None,
            }),
            ConfigValue::Text(_) => ConfigValue::Text(text.to_owned()),
        };
        self.contains(&value).then_some(value)
    }
}

impl ConfigSchema {
    /// Each top-level table is a setting with type, default and optional metadata.
    pub fn parse(text: &str) -> Result<Self> {
        ensure!(
            text.len() <= MAX_CONFIG_BYTES,
            "config.toml exceeds its byte limit"
        );
        let raw: toml::Table = toml::from_str(text)?;
        ensure!(raw.len() <= MAX_CONFIG_KEYS, "too many settings");
        let mut keys = BTreeMap::new();
        for (key, row) in raw {
            ensure!(
                !key.is_empty()
                    && key.len() <= MAX_CONFIG_KEY_BYTES
                    && key
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)),
                "invalid config key {key:?}"
            );
            let row = row
                .as_table()
                .with_context(|| format!("{key}: expected a table"))?;
            let kind = row
                .get("type")
                .and_then(toml::Value::as_str)
                .context("missing config type")?;
            let typed = |value: &toml::Value| {
                let value = match kind {
                    "float" => ConfigValue::Float(
                        value
                            .as_float()
                            .or_else(|| value.as_integer().map(|i| i as f64))?,
                    ),
                    "int" => ConfigValue::Int(value.as_integer()?),
                    "bool" => ConfigValue::Bool(value.as_bool()?),
                    "text" => ConfigValue::Text(value.as_str()?.to_owned()),
                    _ => return None,
                };
                valid_value(&value).then_some(value)
            };
            let field = |name: &str| {
                row.get(name)
                    .map(|value| typed(value).with_context(|| format!("{key}: invalid {name}")))
                    .transpose()
            };
            let description = row
                .get("description")
                .map(|v| {
                    v.as_str()
                        .filter(|s| s.len() <= MAX_CONFIG_TEXT_BYTES)
                        .map(str::to_owned)
                        .with_context(|| format!("{key}: invalid description"))
                })
                .transpose()?;
            let setting = ConfigKey {
                default: field("default")?.with_context(|| format!("{key}: missing default"))?,
                min: field("min")?,
                max: field("max")?,
                description,
            };
            ensure!(
                setting.contains(&setting.default),
                "{key}: default violates bounds"
            );
            keys.insert(key, setting);
        }
        Ok(Self { keys })
    }

    pub(crate) fn read(anchor: &AnchoredDir) -> Result<Self> {
        let (file, meta) = match anchor.open_file(OsStr::new("config.toml"), true) {
            Ok(handle) => handle,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e.into()),
        };
        Self::parse(std::str::from_utf8(&read_bounded_handle(
            file,
            meta,
            MAX_CONFIG_BYTES,
        )?)?)
    }

    pub(crate) fn values(&self, id: &str, ini: &str) -> BTreeMap<String, ConfigValue> {
        let mut values: BTreeMap<_, _> = self
            .keys
            .iter()
            .map(|(key, setting)| (key.clone(), setting.default.clone()))
            .collect();
        if ini.len() > MAX_INI_BYTES {
            return values;
        }
        let mut inside = false;
        for line in ini.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if line.starts_with('[') {
                inside = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) == Some(id);
            } else if inside && !line.starts_with([';', '#']) {
                if let Some((key, text)) = line.split_once('=') {
                    let key = key.trim();
                    if let Some(setting) = self.keys.get(key) {
                        values.insert(
                            key.to_owned(),
                            setting
                                .parse_ini(text.trim())
                                .unwrap_or_else(|| setting.default.clone()),
                        );
                    }
                }
            }
        }
        values
    }
}

pub(crate) fn overrides(home: &Path) -> String {
    let bytes = AnchoredDir::open(home)
        .and_then(|dir| dir.open_file(OsStr::new("codemods.ini"), true))
        .and_then(|(file, meta)| read_bounded_handle(file, meta, MAX_INI_BYTES));
    match bytes {
        Ok(bytes) => String::from_utf8(bytes).unwrap_or_default(),
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) => {
            tracing::warn!("code-mod settings unavailable: {e}");
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn overrides_reject_linked_paths_and_enforce_the_handle_limit() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("home");
        fs::create_dir(&home).unwrap();
        let file = home.join("codemods.ini");
        assert!(overrides(&home).is_empty());

        let config = "[bounty]\ncap_threshold=4\n";
        fs::write(&file, config).unwrap();
        assert_eq!(overrides(&home), config);
        let linked_home = temp.path().join("linked-home");
        crate::files::link_dir(&home, &linked_home);
        assert!(overrides(&linked_home).is_empty());

        let outside = temp.path().join("outside.ini");
        fs::rename(&file, &outside).unwrap();
        fs::hard_link(&outside, &file).unwrap();
        assert!(overrides(&home).is_empty());
        fs::remove_file(&file).unwrap();

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, &file).unwrap();
            assert!(overrides(&home).is_empty());
            fs::remove_file(&file).unwrap();
        }

        fs::write(&file, vec![b'x'; MAX_INI_BYTES]).unwrap();
        assert_eq!(overrides(&home).len(), MAX_INI_BYTES);
        fs::write(&file, vec![b'x'; MAX_INI_BYTES + 1]).unwrap();
        assert!(overrides(&home).is_empty());
    }
}
