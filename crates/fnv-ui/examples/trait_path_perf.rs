//! Run with `cargo run --release -p fnv-ui --example trait_path_perf`.
//! Copy this example unchanged onto the baseline before running it there.

use fnv_ui::{MemSource, Ui};
use std::fmt::Write;
use std::hint::black_box;
use std::time::Instant;

const READS: usize = 128;
const TRAIT_NAMES: [&str; 8] = [
    "x",
    "WIDTH",
    "alpha",
    "User3",
    "_mod_counter",
    "USER15",
    "_tag_flag",
    "missing",
];

fn menu(name: &str) -> String {
    let mut xml = format!(r#"<menu name="{name}"><rect name="Prefab"/><rect name="Meters">"#);
    for row in 0..64 {
        write!(xml, r#"<rect name="Row{row}"><text name="Label">"#).unwrap();
        xml.push_str("<x>1</x><width>1</width><alpha>1</alpha><_mod_counter>1</_mod_counter><_tag_flag>1</_tag_flag>");
        for index in 0..24 {
            write!(xml, "<user{index}>1</user{index}>").unwrap();
        }
        xml.push_str("</text></rect>");
    }
    xml.push_str("</rect></menu>");
    xml
}

fn measure(name: &str, batches: usize, ops_per_batch: usize, mut batch: impl FnMut()) {
    for _ in 0..128 {
        batch();
    }
    let mut samples = [0.0; 7];
    for sample in &mut samples {
        let start = Instant::now();
        for _ in 0..batches {
            batch();
        }
        *sample = start.elapsed().as_nanos() as f64 / (batches * ops_per_batch) as f64;
    }
    println!("{name} samples_ns_per_op={samples:?}");
}

fn main() {
    let source = MemSource::default()
        .with("hud.xml", &menu("HUDMainMenu"))
        .with("pipboy.xml", &menu("InventoryMenu"));
    let mut ui = Ui::new();
    ui.load_menu(&source, "hud.xml").unwrap();
    ui.load_menu(&source, "pipboy.xml").unwrap();
    let paths: Vec<_> = ["HUDMainMenu", "InventoryMenu"]
        .into_iter()
        .flat_map(|menu| (0..64).map(move |r| format!("{menu}/Meters/Row{r}/Label/width")))
        .collect();
    assert_eq!(paths.len(), READS);
    let tile = ui.find_tile("HUDMainMenu/Meters/Row17/Label").unwrap();
    for name in &TRAIT_NAMES[..7] {
        assert!(ui.tile(tile).trait_index(name).is_some());
    }
    assert!(ui.tile(tile).trait_index("missing").is_none());
    measure("trait_index", 300_000, TRAIT_NAMES.len(), || {
        let tile = black_box(ui.tile(tile));
        for name in TRAIT_NAMES {
            black_box(tile.trait_index(black_box(name)));
        }
    });
    measure("resolve_trait_path_uncached", 6_000, READS, || {
        for path in &paths {
            black_box(ui.find_trait(black_box(path)));
        }
    });
    for path in &paths {
        assert_eq!(ui.get_float_cached(path), Some(1.0));
    }
    measure("get_float_cached", 25_000, READS, || {
        for path in &paths {
            black_box(ui.get_float_cached(black_box(path)));
        }
    });
    // Each batch inserts a tile, reads both menus and the inserted trait, then unloads
    // the tile so the working set stays fixed. The unit is one complete batch.
    measure("inject_text_and_129_reads", 12_000, 1, || {
        assert!(ui.inject_text(
            &source,
            "HUDMainMenu/Prefab",
            r#"<rect name="Row"><x>3</x></rect>"#
        ));
        for path in &paths {
            black_box(ui.get_float_cached(black_box(path)));
        }
        assert_eq!(ui.get_float_cached("HUDMainMenu/Prefab/Row/x"), Some(3.0));
        let row = ui.find_tile("HUDMainMenu/Prefab/Row").unwrap();
        ui.unload_tile(row);
    });
}
