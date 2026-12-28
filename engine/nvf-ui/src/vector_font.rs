//! Roboto Condensed, distributed under the OFL in assets/fonts/OFL.txt.
/// The font file, built into the program.
pub const FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/RobotoCondensed[wght].ttf");

/// The em of the entries' and rows' letters and of the small print (the note, the version,
/// "Report a Bug"), in interface units (module notes): cap heights of about 22 and 17.
pub const ENTRY_EM: f32 = 31.0;
pub const SMALL_EM: f32 = 24.0;
/// The weights drawn: the rows' and the titles' (the column, the categories, the tab rail)
/// [design: owner 2026-11-15, "make the menu titles and the category titles bold"].
pub const REGULAR: u16 = 400;
pub const BOLD: u16 = 700;
