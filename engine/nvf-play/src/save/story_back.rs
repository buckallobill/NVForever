//! Telling a co-op guest which items its own save leaves out, and why (#9521,
//! docs/design/coop-shared-progress.md §4.1) [design].
//!
//! - What the host's story gave stays in the host's world: a guest's save takes it off the
//!   character (`fnv_game::coop_story::CoopStory::undo_on`). The guest still carries it
//!   until it leaves, so without a word it looks like a lost save.
//! - One corner message names what a save left out ([`lines`]), each item once while the
//!   guest is in that game (`CoopStory::untold`), not at every autosave.
//! - An item with no name shown to players is left out: an editor ID is not for them. The
//!   save's log line has every one. Perks and spells are only logged.
//! - A save that ends this run (the guest leaves, quits or loads) is told in the run that
//!   follows, once its world is up ([`Carried`]): this run's corner goes with it. A game
//!   that quits tells nothing.

use super::*;
use crate::script_events::Note;
use fnv_sim::FormId;

/// Carries the messages into the next run (`nvforever` `handoff` keeps the variables).
const ENV: &str = "NVF_COOP_STORY_BACK";
/// The names one message lists; more go into another, so none covers the view.
const NAMES: usize = 4;
/// How long a message stays: it is a sentence to read, not an item line.
const SECONDS: f32 = 6.0;

/// The messages for `items` (shown name, how many).
fn lines(items: &[(String, i32)]) -> Vec<String> {
    let name = |(name, n): &(String, i32)| if *n > 1 { format!("{name} ({n})") } else { name.clone() };
    items
        .chunks(NAMES)
        .map(|c| trf("Not kept in your own save, because the host's story gave it to you: {items}", &[("items", &c.iter().map(name).collect::<Vec<_>>().join(", "))]))
        .collect()
}

/// A guest's save left `taken` out: tell the player of those it was not told of yet, now or,
/// when the run `ends`, in the next one.
pub(super) fn tell(world: &mut World, taken: &[(FormId, i32)], ends: bool) {
    let Some(mut st) = world.get_resource_mut::<ScriptState>() else { return };
    let Some(rt) = st.rt.as_mut() else { return };
    let items: Vec<(String, i32)> = rt
        .game
        .coop_story
        .untold(taken)
        .into_iter()
        .filter_map(|(item, n)| rt.game.data.full_names.get(&item).filter(|s| !s.trim().is_empty()).map(|s| (s.clone(), n)))
        .collect();
    let lines = lines(&items);
    if lines.is_empty() {
        return;
    }
    if ends {
        // Beside what an earlier run left untold.
        std::env::set_var(ENV, joined(std::env::var(ENV).ok(), &lines));
        info!("save: told in the next run: {}", lines.join("; "));
    } else {
        show(world, lines);
    }
}

/// `lines` after what `before` carries already, one a line.
fn joined(before: Option<String>, lines: &[String]) -> String {
    before.filter(|b| !b.is_empty()).into_iter().chain(lines.iter().map(|l| l.replace('\n', " "))).collect::<Vec<_>>().join("\n")
}

fn show(world: &mut World, lines: impl IntoIterator<Item = String>) {
    let Some(mut corner) = world.get_resource_mut::<crate::corner_messages::CornerMessages>() else { return };
    for text in lines {
        info!("co-op: {text}");
        corner.push(Note { text, seconds: Some(SECONDS), ..Note::default() });
    }
}

/// What the run before this one left to tell ([`ENV`]), read as this run starts, so what
/// this run's own last save adds goes to the next.
#[derive(Resource, Default)]
pub(super) struct Carried(Option<String>);

impl Carried {
    pub(super) fn from_env() -> Carried {
        Carried(std::env::var(ENV).ok().filter(|s| !s.is_empty()))
    }
}

/// Show what the last run left to tell once the player is in a world: not at the main menu
/// (whose own next run, the loaded save's, tells it) nor under a loading screen.
pub(super) fn tell_carried(world: &mut World) {
    if world.resource::<Carried>().0.is_none()
        || world.get_resource::<crate::main_menu::MainMenu>().is_some_and(|m| m.open)
        || world.get_resource::<crate::loading::Loading>().is_some_and(|l| l.active())
        || world.get_resource::<State<PlayState>>().is_none_or(|s| *s.get() != PlayState::Playing)
        || world.get_resource::<ScriptState>().is_none_or(|s| s.loading())
    {
        return;
    }
    let text = world.resource_mut::<Carried>().0.take().unwrap_or_default();
    std::env::remove_var(ENV);
    show(world, text.lines().map(str::to_string).collect::<Vec<_>>());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corner(world: &mut World) -> Vec<String> {
        world.resource_mut::<crate::corner_messages::CornerMessages>().take_announced().into_iter().map(|(t, _, _)| t).collect()
    }

    #[test]
    fn a_message_names_a_few_items_with_their_counts() {
        assert!(lines(&[]).is_empty());
        let items: Vec<(String, i32)> = [("Test Beret", 1), ("Test Tonic", 5), ("C", 1), ("D", 1), ("E", 1)].map(|(n, c)| (n.to_string(), c)).into();
        assert_eq!(
            lines(&items),
            ["Not kept in your own save, because the host's story gave it to you: Test Beret, Test Tonic (5), C, D", "Not kept in your own save, because the host's story gave it to you: E"]
        );
    }

    #[test]
    fn what_a_last_save_left_to_tell_waits_for_the_next_runs_world() {
        assert_eq!(joined(None, &["a".into(), "b\nc".into()]), "a\nb c");
        assert_eq!(joined(Some("a".into()), &["b".into()]), "a\nb");
        let mut world = World::new();
        world.init_resource::<crate::corner_messages::CornerMessages>();
        world.insert_resource(ScriptState::over_no_plugins());
        world.insert_resource(Carried(Some("a\nb".into())));
        world.insert_resource(State::new(PlayState::Loading));
        tell_carried(&mut world);
        assert!(corner(&mut world).is_empty(), "not under a loading screen");
        world.insert_resource(State::new(PlayState::Playing));
        tell_carried(&mut world);
        assert_eq!(corner(&mut world), ["a", "b"]);
        tell_carried(&mut world);
        assert!(corner(&mut world).is_empty(), "once");
    }
}
