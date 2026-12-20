use super::{actor, fixture, game, S_DEAD_END, T_DEAD_END};
use fnv_game::{trace::EventKind, voice::VoiceLengths, Game};
use fnv_sim::FormId;
use std::sync::{atomic::{AtomicUsize, Ordering}, Arc};

const VOICE: &str = r"sound\\voice\\test.esm\\npc\\test.ogg";

#[derive(Default)]
struct VoiceProbe(AtomicUsize);

impl VoiceLengths for VoiceProbe {
    fn response_seconds(&self, _: FormId, _: usize, _: Option<FormId>) -> Option<f64> {
        None
    }

    fn response_path(&self, info: FormId, index: usize, _: Option<FormId>) -> Option<String> {
        assert_eq!((info, index), (FormId(S_DEAD_END), 0));
        self.0.fetch_add(1, Ordering::Relaxed);
        Some(VOICE.into())
    }
}

fn register(g: &mut Game<'_>) {
    g.run_query(r#"
Begin Function {}
SetEventHandler "ITR:OnDialogueText" (Begin Function {ref speaker, ref topic, ref info, string_var subtitle, string_var voicePath}
    PrintC "%i|%i|%i|%z|%z" speaker topic info subtitle voicePath
End)
End
"#, Default::default()).unwrap();
}

fn prints<'a>(g: &'a Game<'_>) -> Vec<&'a str> {
    g.events.iter().filter_map(|e| match &e.kind {
        EventKind::ScriptPrint { text, .. } => Some(text.as_str()),
        _ => None,
    }).collect()
}

fn expected(path: &str) -> String {
    format!("{:08X}|{T_DEAD_END:08X}|{S_DEAD_END:08X}|Hmm|{path}", actor().0)
}

#[test]
fn a_voiced_conversation_response_dispatches_the_file_path() {
    let f = fixture();
    let mut g = game(&f);
    let voice = Arc::new(VoiceProbe::default());
    g.voice = Some(voice.clone());
    register(&mut g);
    assert_eq!(g.start_dialogue(actor(), Some(FormId(T_DEAD_END))), Ok(FormId(S_DEAD_END)));
    assert_eq!(prints(&g), [expected(VOICE)]);
    assert_eq!(voice.0.load(Ordering::Relaxed), 1);
}

#[test]
fn an_unvoiced_world_response_dispatches_an_empty_path() {
    let f = fixture();
    let mut g = game(&f);
    register(&mut g);
    assert_eq!(g.say_by_script(actor(), Some(FormId::PLAYER_REF), FormId(T_DEAD_END), true), Some(FormId(S_DEAD_END)));
    assert_eq!(prints(&g), [expected("")]);
}

#[test]
fn without_a_handler_the_response_starts_without_resolving_a_voice_path() {
    let f = fixture();
    let mut g = game(&f);
    let voice = Arc::new(VoiceProbe::default());
    g.voice = Some(voice.clone());
    assert_eq!(g.start_dialogue(actor(), Some(FormId(T_DEAD_END))), Ok(FormId(S_DEAD_END)));
    assert!(g.events.iter().any(|event| matches!(event.kind, EventKind::ResponseSaid { info, .. } if info == FormId(S_DEAD_END))));
    assert_eq!(voice.0.load(Ordering::Relaxed), 0);
    assert!(prints(&g).is_empty());
}

#[test]
fn dialogue_text_handler_reads_the_emotion_of_each_response() {
    let f = fixture();
    let mut g = game(&f);
    g.run_query(r#"
Begin Function {}
SetEventHandler "ITR:OnDialogueText" (Begin Function {ref speaker, ref topic, ref info, string_var subtitle, string_var voicePath}
    int emotion
    let emotion := speaker.GetDialogueEmotion
    PrintC "%z|%g" subtitle emotion
End)
End
"#, Default::default()).unwrap();
    g.start_dialogue(actor(), None).unwrap();
    assert_eq!(prints(&g), ["First|3"]);
    assert!(g.skip_response());
    assert_eq!(prints(&g), ["First|3", "Second.|5"]);
}
