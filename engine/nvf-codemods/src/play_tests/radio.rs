use crate::codemod_p4b::Phase4bBridge;
use crate::hooks_impl::{combat_hooks_from_p4b, from_radio_line_view, to_radio_line_view};
use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use fnv_codemod::phase4b::{Phase4bCommand, Phase4bHost, RadioSource, SourceLine};
use nvf_play::codemod_hooks::{CodemodCombatHooks, RadioSourceLineView};
use nvf_play::radio::codemod_test_support::{self, RadioFixture};

fn owner() -> OwnerScope {
    OwnerScope::new(SessionEpoch(1), "test", InstanceGeneration(1), TierKind::Gameplay)
}

fn command(spec: Option<RadioSource>) -> Phase4bCommand {
    Phase4bCommand::SetRadioSource { owner: owner(), key: "car".into(), spec }
}

impl RadioFixture for Phase4bBridge {
    fn hooks(&self) -> CodemodCombatHooks {
        combat_hooks_from_p4b(self.clone())
    }

    fn set(
        &self,
        station: u32,
        pos: [f32; 3],
        range: f32,
        volume: f32,
        listener_inside: bool,
        line: Option<RadioSourceLineView>,
    ) {
        self.execute(command(Some(RadioSource {
            station,
            pos,
            range,
            volume,
            listener_inside,
            line: line.map(from_radio_line_view),
        })))
        .unwrap();
    }

    fn stop(&self) {
        self.execute(command(None)).unwrap();
    }

    fn current_line(&self) -> Option<RadioSourceLineView> {
        self.radio_source_line(&owner(), "car").map(to_radio_line_view)
    }

    fn has_stations(&self) -> bool {
        !self.game_stations().is_empty()
    }
}

#[test]
fn only_a_heard_mod_receiver_can_start_a_local_programme() {
    codemod_test_support::check_heard_receiver(&Phase4bBridge::new());
}

#[test]
fn an_inside_receiver_does_not_play_the_pipboys_injected_track() {
    codemod_test_support::check_injected_track(&Phase4bBridge::new());
}

#[test]
fn an_inside_receiver_keeps_the_music_down_under_the_pause_menu() {
    codemod_test_support::check_music_under_the_menu(&Phase4bBridge::new());
}

#[test]
fn guest_follows_existing_radio_without_requesting_it_and_respects_music_setting() {
    codemod_test_support::check_guest_receiver(&Phase4bBridge::new());
}

#[test]
fn supplied_radio_files_expire_with_the_source_and_give_no_cover() {
    codemod_test_support::check_supplied_files(&Phase4bBridge::new());
}

#[test]
fn station_snapshots_expire_even_without_receivers() {
    codemod_test_support::check_station_snapshots(&Phase4bBridge::new());
}

#[test]
fn neither_source_path_can_traverse_parent_directories() {
    let bridge = Phase4bBridge::new();
    let valid = |file: &str, flat_file: &str| {
        let spec = RadioSource {
            station: 1,
            pos: [0.0; 3],
            range: 100.0,
            volume: 0.5,
            listener_inside: false,
            line: Some(SourceLine {
                file: file.into(),
                flat_file: flat_file.into(),
                song: true,
                into: 1.0,
            }),
        };
        bridge.execute(command(Some(spec))).is_ok()
    };
    let good = r"sound\songs\a.ogg";
    let bad = r"sound\..\x.ogg";
    assert!(valid(good, good));
    assert!(!valid(bad, good));
    assert!(!valid(good, bad));
}
