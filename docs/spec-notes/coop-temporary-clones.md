# Co-op temporary clones (#9436)

Temporary clones and the record a retired one leaves in a save are described in
[temporary scene bases](temporary-scene-bases.md).

- Every game numbers its own clones, so a clone's number means another form, or none, in
  another game. Items, looks and drops of a clone stay in the game that made it, and so do its
  references, except the placed scene clones below [design].
- Created references of two games can have the same number. While this game's own clone is
  live at a number, the other game's changes, poses and carries for that number leave it
  alone. A pickup refusal that names a clone takes nothing from this player [design].
- A reference placed at a retired clone's number replaces that record, only once it is
  placed. A clone deleted since the game was started or loaded counts as retired for the
  other game's new reference, and for nothing else it sends. The guest's kept solo world is not touched, so a save still holds the record
  ([co-op saves](../design/coop-save.md)) [design].

## Shared scene clones (#9437)

- A placed reference of a temporary clone is shared with the guests when the clone can be drawn
  as plain scenery: a static, a movable static, a miscellaneous item or a projectile record
  without a script, whose changed fields are all ones the receiving game supports. Any other clone, and a clone in an
  inventory, stays in its own game [design].
- The host sends such a placement as one description: the record it was cloned from, the changed
  fields, the cell, place, scale and count, and whether it is enabled. It goes only to a player
  that agreed to the optional feature 9437; the others see nothing, as before [design].
- A guest makes its own clone and its own reference for it, with numbers of its own, and keeps
  which host numbers they stand for. A guest's copy is for display: it cannot be put in an
  inventory or placed by a script, and it is not written to a save [design].
- A guest that carries its copy keeps it where it holds it, and the host's follows. Once it is at
  rest, the guest follows the host again [design].
- Limits: 940 bytes of changed fields for a clone, 512 placements, 256 clones and 256 KiB of
  fields in all. What does not fit is not shared [design].
