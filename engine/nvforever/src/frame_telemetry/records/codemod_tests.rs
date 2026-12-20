use super::*;

fn frame(codemod_ns: BTreeMap<String, u64>) -> Vec<u8> {
    Record {
        seq: 3,
        t_ns: 1_000,
        payload: Payload::Frame(Frame {
            main_frame: 3,
            duration_ns: Some(17),
            phase: Phase::Gameplay,
            markers: Vec::new(),
            codemod_ns,
        }),
        attempts: AttemptCounts::default(),
    }
    .line()
    .unwrap()
}

#[test]
fn code_mod_timings_are_optional_and_the_largest_supported_map_still_fits() {
    let vanilla: Value = serde_json::from_slice(&frame(BTreeMap::new())).unwrap();
    assert!(vanilla.get("codemod_ns").is_none());

    let times = (0..fnv_save::MAX_CODE_MODS)
        .map(|i| (format!("hello-{i:034}"), u64::MAX))
        .collect::<BTreeMap<_, _>>();
    let line = frame(times.clone());
    assert!(line.len() > MAX_PAYLOAD);
    let modded: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(modded["codemod_ns"], json!(times));
}
