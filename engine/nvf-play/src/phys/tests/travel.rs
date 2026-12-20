use super::*;

mod timing;

/// The support lives in the western cell but reaches across the seam, as at a door
/// placed near a cell boundary. It must be present before arrival is resolved.
fn cell_with_neighbor_support(job: &Job) -> Prepared {
    let mut cell = fake_cell(job);
    if job.cell == PhysCell::Exterior(-1, 0) {
        let entry = &mut cell.refs[0];
        let placement = entry.placement.as_mut().unwrap();
        placement.position = [-20.0, 1500.0, 120.0];
        entry.shapes.as_mut().unwrap().prepared = Some(PreparedRef::new(
            &PhysParams::default(),
            &RefPose::from_placement(placement),
            &[object(50.0, Motion::Static)],
        ));
    }
    cell
}

#[test]
fn arrival_matches_inline_with_support_from_its_neighbor() {
    let data = play_data();
    let sim = sim();
    let ctx = LoadCtx { d: &data, sim: &sim, data: None };
    let feet = [5.0, 1500.0, 180.0];
    let mut inline = state(false);
    let mut parallel = state(false);
    inline.fake = Some(cell_with_neighbor_support);
    parallel.fake = inline.fake;

    for (x, y) in cells::wanted((0, 0)) {
        inline.load(&ctx, PhysCell::Exterior(x, y));
    }
    parallel.load_arrival(&ctx, feet);
    let expected = inline.arrive_player(feet);
    let actual = parallel.arrive_player(feet);

    let support = expected.support.expect("support from the neighboring cell");
    assert!(support.point[2] > 160.0, "the box must win over the terrain");
    let actual_support = actual.support.expect("same neighboring support");
    assert_eq!(actual_support.owner, support.owner);
    assert_eq!(actual_support.point.map(f32::to_bits), support.point.map(f32::to_bits));
    assert_eq!(actual.feet.map(f32::to_bits), expected.feet.map(f32::to_bits));
    assert_eq!(fingerprint(&parallel), fingerprint(&inline));
}
