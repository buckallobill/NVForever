# NVForever's own labels in the language chosen

How the labels NVForever writes where no plugin has a text follow the Language row
(#6511; the first version of these rules is munument1's, pull request #6512).

- **Order** [design]: the load order's game setting, a mod's or script's text, then
  NVForever's own word through `fnv_util::words` (`lang/*.toml`), then English. Only the third
  is translated, also when a plugin's text is spelled like one of our English words.
- **Menu files** [design]: `&-sName;` answered by `fnv_ui::strings::BUILT_IN` reads
  `strings::shown`. The tree keeps what the file wrote for each trait that holds such a label
  (alone, in a longer text or in an operator) and reads it again at the first update after a
  change of language; copies and measures follow as after any write. A trait a script or
  another plugin's text wrote is left alone. `Ui::shorten_label` puts an engine's shorter word
  in a narrow card and leaves the trait a label.
- **Letters** [design, #9920]: a word is shown in the chosen language only when every letter of
  it has a font to be drawn with; else it is the English word (`words::set_undrawn`, kept by
  `nvf_play::cjk_font::check_words`). Letters outside CJK have the built-in sharp font behind the
  game's (fonts.md §2.3), so only Korean and Chinese can wait: until the system's font is read,
  or for good on a machine with none. The Language row lists those two by their English names
  until then.
- **Scripts** [design]: `GetStringSetting` of such a setting reads the same text as the menu.
  A localized install's own setting would read localized there too [hypothesis].
- **Identity** [design]: log lines, test aids, file names and settings use the English word or
  a key (`Page::log_name`, `Row::key`, `save_words::kind_logged`); only what is drawn goes
  through the language.
- **One English word, two meanings** [design]: the word stays English until it has a line of
  its own (`strings::OTHER_MEANING`; the list is in `lang/README.md`).
