mod support;

#[test]
fn below_assets_and_play() {
    support::check("nvf-ui", "fnv-ui", &["nvf-play", "nvf-assets", "fnv-codemod", "nvforever"]);
}
