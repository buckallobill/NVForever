//! What the AI may ask about furniture and actor assets. The AI (`fnv_ai`) reads no files
//! and `fnv_actor`, which reads them, does not know the AI: the question lives here,
//! below both, so a runner hands the AI its answers without an adapter
//! (docs/spec-notes/furniture.md §9).

use crate::FormId;

/// Whether an actor's skeleton has clips to use a piece of furniture with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Supported,
    /// A creature whose skeleton is known, and the tree gives it nothing to use this
    /// furniture with. Never said of a person.
    Unsupported,
    /// The skeleton or the assets could not be read: not evidence of missing clips.
    Unknown,
}

/// What the actor asking is, by its own record (its base, or a leveled base's pick),
/// whatever template its model comes from. `Person`: an `NPC_`. `Creature`: a `CREA`.
/// `Unresolved`: neither could be found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorKind {
    Person,
    Creature,
    Unresolved,
}

/// Facts that do not change during a run. Answers are looked up, never read from files
/// while choosing.
pub trait FurnitureFacts: Send + Sync {
    /// The marker IDs of the model of a furniture base that its marker flags enable.
    /// `None`: not known (no model, or it could not be read).
    fn marker_ids(&self, furniture_base: FormId) -> Option<&[u8]>;

    /// Whether an actor of this kind on the skeleton `skeleton` (its `MODL`, as written)
    /// fits a furniture base. An empty `skeleton` has not been resolved.
    fn fit(&self, kind: ActorKind, skeleton: &str, furniture_base: FormId) -> Fit;

    /// How many actors may use one piece of a furniture base at once: its enabled
    /// markers when every marker of its model is a seat of its own (ID 14 or 15: benches,
    /// a table's stools), one otherwise and when nothing is known. The same rule as the
    /// engine's seating (docs/spec-notes/furniture.md §5, question 3) [design].
    fn users_at_once(&self, furniture_base: FormId) -> usize {
        let _ = furniture_base;
        1
    }

    /// Where in the world an actor may start getting onto a piece of a furniture base that
    /// stands at `pos` with heading `heading` (its Z rotation) and scale `scale`: its
    /// enabled entry markers that nobody has. `others` are where the others who have the
    /// piece are, or are going, to use it: each has the marker the engine's seating would
    /// give it from there. The same rule as that seating (docs/spec-notes/furniture.md §5,
    /// questions 1 and 3) [design]. Empty when none is free or nothing is known.
    fn free_entries(&self, furniture_base: FormId, pos: [f32; 3], heading: f32, scale: f32, others: &[[f32; 3]]) -> Vec<[f32; 3]> {
        let _ = (furniture_base, pos, heading, scale, others);
        Vec::new()
    }
}
