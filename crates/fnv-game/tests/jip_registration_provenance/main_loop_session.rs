use super::{capture, compile, fixture, game, query};

#[test]
fn session_does_not_rebind_a_reused_compile_script_handle() {
    let f = fixture();
    let mut g = game(&f);
    let id = compile(&mut g, "mainloop_valid.gek", false);
    query(&mut g, "SetGameMainLoopCallback (CompileScript \"mainloop_valid.gek\") 1 1 1");
    let session = g.take_session();

    let mut restored = game(&f);
    assert_eq!(compile(&mut restored, "mainloop_zero_reg.gek", false), id);
    let warnings = capture(|| restored.put_session(session));
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0]["error"].as_str().unwrap().contains("original function script is unavailable"));
    assert!(capture(|| restored.tick()).is_empty());
}
