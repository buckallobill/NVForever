//! A code mod's own words in the player's chosen language (Code Mods 0.4 `lang-v04`,
//! #6540) [design].
//!
//! A package may carry `assets/lang/<id>.toml`, one per language, in the form of
//! NVForever's own `lang/` files: a `[words]` table of `"English" = "translation"`. The
//! English text is the key, so a mod with no file for a language shows its English. The
//! files are under `assets/` because that folder is already packaged and read confined to
//! the package (`Package::read_asset`).

use std::collections::BTreeMap;

/// The largest language file read, the most lines kept and the longest line side.
pub const MAX_LANG_BYTES: usize = 256 * 1024;
pub const MAX_LANG_WORDS: usize = 4096;
pub const MAX_LANG_TEXT_BYTES: usize = 2048;
/// The language with no file: the mod's own text is English.
pub const ENGLISH: &str = "en";

/// Whether `id` may name a language file: lower-case letters, digits and hyphens.
pub fn valid_language_id(id: &str) -> bool {
    (1..=16).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The `[words]` of a language file. Lines whose key or value is not text, is empty or is
/// over [`MAX_LANG_TEXT_BYTES`] are left out; no more than [`MAX_LANG_WORDS`] are kept.
pub fn parse(text: &str) -> Result<BTreeMap<String, String>, String> {
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
    let Some(words) = table.get("words").and_then(|w| w.as_table()) else { return Ok(BTreeMap::new()) };
    Ok(words
        .iter()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty() && k.len() <= MAX_LANG_TEXT_BYTES && v.len() <= MAX_LANG_TEXT_BYTES)
        .take(MAX_LANG_WORDS)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_language_file_is_a_words_table() {
        let words = parse("name = \"Deutsch\"\n[words]\n\"Light fire\" = \"Feuer anzünden\"\n\"Craft\" = \"Herstellen\"\n\"Bad\" = 3\n\"Empty\" = \"\"\n").unwrap();
        assert_eq!(words.len(), 2);
        assert_eq!(words["Light fire"], "Feuer anzünden");
        assert!(parse("name = \"x\"").unwrap().is_empty(), "no [words]: nothing");
        assert!(parse("[words").is_err());
        assert!(valid_language_id("pt-br") && valid_language_id("de") && !valid_language_id("../x") && !valid_language_id("") && !valid_language_id("DE"));
    }
}
