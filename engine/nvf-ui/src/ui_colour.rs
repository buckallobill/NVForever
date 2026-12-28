use crate::interface::AMBER_RGB;

/// The named colours, the default first [design, module notes].
pub const PRESETS: [(&str, [u8; 3]); 4] = [("Amber", AMBER_RGB), ("Green", [26, 255, 128]), ("Blue", [46, 207, 255]), ("White", [230, 240, 255])];
