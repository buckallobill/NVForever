#[path = "../../nvf-ui/tests/support/mod.rs"]
mod support;

#[test]
fn no_play_or_guest_runtime_even_in_tests() {
    support::check("nvf-tool-kit", "nvf-ui", &["nvf-play", "fnv-codemod", "nvforever"]);
}
