# Ammunition in a guest save

[documented] A visiting player keeps their own world and brings home their current
character (docs/design/coop-save.md section 5). Leaving normally loads the guest's
autosave (engine/nvforever/src/coop/leave.rs, Leaving::Left).

[observed] At a387cb135d, engine_snapshot records the magazine, loaded type and
choices by weapon. Loading restores the choices even without a magazine
(engine/nvf-play/src/save.rs, lines 1483-1485 and 1645-1648).

[design] Take all three from the guest at save time. An empty list of choices
clears the old list. A missing magazine does not erase choices for other weapons.
