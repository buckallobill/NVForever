# Items whose pickup moves the story

What some of the original's items do from their own script when the player gets them. The
co-op rule built on it is NVForever's own: `docs/design/coop-shared-progress.md` §6.1 and
`crates/fnv-game/src/coop_story_items.rs` (issue #6105) [design].

**How it was read.** First on 2026-12-24 with a throwaway script of our own over the plugin
files. Everything below was read again on 2026-12-25 with `fnvtool` 0.10.1 on the GOG copy:
the scripts with `fnvtool script decompile --form` over FalloutNV.esm and the four story
add-ons, the items and the bodies with `fnvtool esm decode`, the placed references with
`fnvtool world refs` (`--interiors`, and `--world` for each of the 14 worldspaces). FormIDs
of the add-ons are given with `xx` for the plugin's place in the load order.

## 1. The Hidden Valley patrol holotapes

- MISC `HVMissionDisc01` to `HVMissionDisc03` (0x0015D9DB, 0x0015D9D8, 0x0015D9D9) carry SCPT
  0x0015D9D5, 0x0015D9D4 and 0x0015D9D3. The OnAdd block of each gives the player a note, shows a
  place on the map, counts the find in a variable of the quest `VDialogueHiddenValley`, moves
  objectives and takes the item away again [observed: FalloutNV.esm, `fnvtool script decompile`].
- They lie on three dead people, one on each: NPC_ `HVPaladinDead02` (0x0015A7B4),
  `HVPaladinDead03` (0x0015A7B5) and `HVPaladinDead06` (0x0015A7B8). No placed reference has one of
  the three items as its base, so none lies loose [observed: FalloutNV.esm, the CNTO entries with
  `fnvtool esm decode`, the references with `fnvtool world refs`].

## 2. One block that moves the story and acts on the player

- **A Sunset Sarsaparilla star cap**, SCPT 0x00169E13: with the first one the block brings people into
  the world and marks that in a quest's variable, so it does so once [observed: FalloutNV.esm,
  `fnvtool script decompile`].
- **Three bounty heads**, SCPT 0x000F81C1, 0x000F81C3 and 0x000F81C4: the block kills the head's owner
  with the player as the killer, and moves the bounty quest's objectives [observed: FalloutNV.esm,
  `fnvtool script decompile`].
- **The add-ons' snow globes**, SCPT xx00FE81 (DeadMoney.esm), xx00EDF4 (HonestHearts.esm), xx00CDC7
  (OldWorldBlues.esm) and xx004686 (LonesomeRoad.esm): the block makes the globe's statue with a
  PlaceAtMe inside an expression and moves it to its place, pays the player and takes the item away
  [observed: those plugins, `fnvtool script decompile`].

## 3. A block that guards itself and takes its item away

- **The weapon schematics**, SCPT 0x000BAFF3 to 0x000BAFF9 and 0x000EFB3D: the block runs only while a
  variable of its own is unset, sets it, and removes the item. Which note it gives goes by the note the
  player has already, so each further copy improves it until the best is reached [observed:
  FalloutNV.esm, `fnvtool script decompile`].
- That the next copy starts with that variable unset again is needed for this to work for one player
  [hypothesis: from the script's shape, not measured in the original].
