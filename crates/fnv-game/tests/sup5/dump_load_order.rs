use super::{fixture, folders, game, q};

#[test]
fn appends_delimited_load_order_blocks() {
    let mut f = fixture();
    f.data.load_order.extend((1..=10).map(|i| format!("Synthetic{i}.esp")));
    let mut g = game(&f);
    let (game_dir, layer) = folders();
    let root = layer.join("GameRoot");
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("SUPNVSE.log");
    std::fs::write(&path, b"earlier log entry").unwrap();

    q(&mut g, "DumpLoadOrder");
    q(&mut g, "DumpLO");

    let block = concat!(
        "---Load order---\r\n",
        "00 (0):Sup5.esm\r\n",
        "01 (1):Synthetic1.esp\r\n",
        "02 (2):Synthetic2.esp\r\n",
        "03 (3):Synthetic3.esp\r\n",
        "04 (4):Synthetic4.esp\r\n",
        "05 (5):Synthetic5.esp\r\n",
        "06 (6):Synthetic6.esp\r\n",
        "07 (7):Synthetic7.esp\r\n",
        "08 (8):Synthetic8.esp\r\n",
        "09 (9):Synthetic9.esp\r\n",
        "0A (10):Synthetic10.esp\r\n",
        "---Load order end---\r\n",
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), format!("earlier log entry\r\n{block}{block}"));
    assert!(!game_dir.join("SUPNVSE.log").exists());
}
