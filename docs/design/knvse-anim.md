# kNVSE animation paths in NVForever (N5)

kNVSE lets scripts swap the animation files actors and weapons play, and play sequence
files directly. NVForever's mod lists call SetActorAnimationPath about 2,150 times
(docs/handoff/nvse-next-batch.md). This note says how it fits the engine. Facts are from
the kNVSE pages in the wiki export `[documented]` and the peer's knvse-anim set in the
original game (kNVSE 37) `[observed]`. No kNVSE source is read.

## 1. What the original does [observed: knvse-anim]

- A sequence is named by its path under `meshes`, in the spelling it was first loaded
  under, and lookups compare it exactly: `IsAnimSequencePlaying` with
  `characters\_male\locomotion\mtidle.kf` reads 0 while the game plays
  `Characters\_Male\Locomotion\mtidle.kf`. A sequence a script loads keeps the
  script's spelling.
- `GetPlayingAnimSequencePaths` gives 8 slots, the body's main clip first.
- `SetActorAnimationPath first enable path` returns 1 when the file exists, 0 when
  it does not; disabling returns 1. The replacement applies to the group the file's
  sequence belongs to (`h2hidle.kf` is H2HIdle, so Idle is unchanged).
- `PlayAnimationPath` plays at once: `IsAnimSequencePlaying` reads 1 in the same frame.
  `ActivateAnim` adds a sequence to the active ones.

## 2. The split

- **Game side (`fnv_extender::nvse_anim`, slice 1, built):** what scripts asked (the
  replacement paths by actor or weapon and by view; the sequences scripts played) and
  the getters, answered from what the engine tells: the clip each actor's body plays
  (`AnimState::clip`, a path under meshes) and its movement group.
- **Engine side, slice 1 (built):** `nvforever` anim_state.rs tells each NPC's clip
  from its locomotion set.
- **Engine side, slice 2 (built for locomotion, `nvforever` anim_paths.rs):** an actor
  with replacement paths plays from its own copy of the standing set, a file whose stem
  is `mt` + a move's group taking that move; taking the paths back restores the shared
  set. The replacement clips are read on the read pool first; the actor keeps the set it
  plays until they are in, a few frames (read in the frame its body was first drawn, three
  clips took 25 ms of it [observed 2026-12-06, #5771]). Still to build: the idles,
  script-played sequences and first person. The original plan: the locomotion and idle
  code asks the game for an actor's replacement of a group before taking the set's clip:
  a per-actor clip
  set made from the shared one with the replaced moves (`Locomotion::set` is an
  `Arc<ClipSet>` shared per skeleton and body, so a replacement clones it for that
  actor), and a script-played sequence goes through the idle player as a special idle.
  The player's first-person clips the same way. The group of a replacement file is its
  sequence's name (`h2hidle.kf` → H2HIdle), read when the file is loaded.
- **Spelling:** NVForever's paths do not keep the original's spelling, so the game side
  compares paths without regard to case [decision; the original compares exactly].

## 3. The folders (2026-11-03, #1461)

kNVSE's AnimGroupOverride folders (`meshes\AnimGroupOverride`, JSON files naming a form,
a folder of KF files and a condition) are read by `fnv_extender::nvse_anim_folders`
(docs/spec-notes/knvse-anim-folders.md). Each drawn actor's holding entries give files
that come before SetActorAnimationPath's in `Game::anim_overrides`, which the engine's
slice 2 plays; CopyAnimationsToForm copies the entries too.

## 4. The second slice (2026-11-01)

GetAnimationAttributes, Get/SetGlobalAnimTime, the blend functions, SetAnimWeight,
SetAnimAdditive, the text-key functions, CopyAnimationsToForm and the rest are built on
the game side (`nvse_knvse.rs`, docs/spec-notes/ext-knvse.md). `AllowAttack` cooldown
and flinch release is consumed for the player in `nvf-play` (`combat.rs`), and player
playback consumes per-view script-sequence weights (`SetAnimWeight`), additive poses
(`SetAnimAdditive`), blend transition durations/priorities/views/`timeSync` phase
alignment (`CrossFadeAnims`, `BlendToAnim`, `BlendToAnimFromPose`), and clip metadata
publication (`Game::set_sequence_info` from `anim_state.rs` and `script_sequences.rs`)
[design].

### 4.1 The engine's own clips (2026-12-26)

SetAnimSequenceFrequency, SetAnimCurrentTime, SetAnimWeight, AddAnimTextKey and
SetAnimTextKeys also act on the clips the engine plays by itself, on the player and on
drawn actors (`nvforever` `clip_edits.rs`; the player's in `player_body.rs`). Before, they
reached only sequences a script had started: a pistol reload at frequency 0.5 took its usual
1.28 s, a set time moved nothing, and an added `ScriptLine:` never ran [observed: NVForever,
2026-12-26]. Now that reload takes 2.6 s, and a key on a standing clip runs four times as
often at frequency 4 and not at all at 0 [observed: NVForever, 2026-12-26].

- **Which clip:** the file's path, the sequence's name, then `"*"` (a frequency); the path
  alone for the others.
- **Frequency:** in place of the file's own [documented: GECK wiki
  SetAnimSequenceFrequency sets a sequence's frequency]. The engine's rate for the clip
  (Agility on a reload, a weapon's speed, a walk's pace) still multiplies it [design]. 0
  holds the clip, and with it the reload or the blow it times.
- **The weapon goes with its clip [design]:** the cycle counts its phases by itself, so each
  frame it is told how much further the clip went than the time that passed
  (`Cycle::move_clip`): a reload at half speed loads the magazine after twice the time. An
  automatic weapon's pause between shots is its Fire Rate, not a clip's length, and stays.
  An attack's up and down forms go at the level form's frequency.
- **Time and weight** are for the clip as it plays now: started again, it is whole
  [design]. A time set on the player's weapon clip in one view moves the other view's too.
- **Text keys** come in place of the file's wherever the engine reads them: sounds,
  `ScriptLine:`, `Hit`, the next attack and the rest. The clips stay the shared, read-only
  ones (`KeyEdits`), one copy of each file whichever thread read it
  (`GameData::shared_clip`), told by its address. An NPC's gun takes new key times the next time its clips are read.
- **Left:** special idles, furniture and jump clips; a weight on an actor's movement, draw
  or holster clip.

## 5. The player, conditions and folders (2026-11-13)

- **Conditions** [documented: SetActorAnimationPath, `pollConditionFunction
  conditionFunction`]: a path's condition function is kept with it
  (`AnimPaths::conditions`). `Game::anim_overrides_now` runs each condition on the
  actor (`this`) and keeps the paths whose condition holds; the engine asks every
  frame, which covers polling [hypothesis: the original also stops an override midway
  when `pollConditionFunction` is 1 and its condition turns false]. `Game::anim_overrides`
  (shared borrow, NPCs) leaves conditional paths out.
- **Folders** [documented: "Path may also be a folder containing KF files"]: a path
  that is not a file gives the `.kf` files directly in the folder (`nvse_anim::kf_files`),
  loose or in an archive [hypothesis: the archived ones]; SetActorAnimationPath returns 0
  when a path gives none.
- **Stacking** [documented: "the previous override will be restored once the other mod
  disables"]: enabling a path again puts it on top; a later file of a clip's name wins.
- **The player** (`nvforever` player_body.rs, `apply_anim_overrides`): each frame the
  game's list for each view (third person: first person off; first person: on) gives each
  rig a map of clip names to the replacement paths that could stand for each. `Rig::clip`
  takes a replacement before the rig's own folder: one in a folder that ends as the clip's
  candidate's does (`locomotion\male\`), else one not in the other sex's folder
  [hypothesis: a replacement is named as the clip it replaces, as the mods' folders do, or
  as it with more after that; docs/spec-notes/knvse-anim-folders.md §3, #9842]. A change clears the rig's chosen clips. [design] Newly selected replacement
  paths start reading and parsing on the asset read pool. Completed reads are cached for
  the next pick. Each view keeps its last complete map until the replacement reads
  settle, then activates the new map as a unit. The rig reuses parsed clip metadata by
  normalized path when an override returns.
- **Seen in Blue Moon:** Enhanced Movement's sprint plays `EM_SprintM\mtfastforward.kf`
  (third person) and `EM_Sprint_1stPerson\mtfastforward.kf` (first) while sprinting, the
  vanilla ones otherwise; Titans of the New West's power armour puts 408 third-person
  files on the player (`AnimGroupOverride\TNW\_male\…`), and its walk plays them.
- **Weapon paths** [documented: SetWeaponAnimationPath; hypothesis: they apply to
  whoever holds the weapon]: the files of the weapon an actor has equipped come after
  the folders' and before the actor's own paths (`Game::weapon_overrides`), for NPCs and
  the player alike.
- **Script-played sequences on the player** (`nvforever` script_sequences.rs,
  docs/spec-notes/player-script-sequence-bridge.md): PlayAnimationPath's and
  ActivateAnim's sequences are requests in `AnimPaths::sequences`, played on the player's
  rigs beside locomotion; PlayAnimationPath's finish by themselves, ActivateAnim's stay
  until DeactivateAnim takes them back [documented: ActivateAnim, "adds a sequence to the
  active ones"] (smoke `knvse-player-sequences`). An earlier slice of this branch played
  them through the idle slot and a layer list of its own; that went when the request
  model reached main (#2395), so one sequence is not played twice.
- **Script-played sequences on NPCs** (`nvforever` idles.rs, `play_npc_sequences`):
  PlayAnimationPath's sequence starts on the drawn actor's idle slot, bound to its
  skeleton, once or looping as on the player; DeactivateAnim stops it; an actor out of
  view starts it again when drawn (smoke `knvse-npc-sequences`). ActivateAnim's layered
  sequences play on `BlendPlayer::script_layers` with explicit sequence priority, weight,
  ease-in/ease-out, clock/seek, and additive reference poses [design].
- **Player body clip reporting** (`nvforever` anim_state.rs, player_body.rs): the active
  rig's main body clip is reported in `AnimState::clip` and its header published via
  `Game::set_sequence_info` for both player and NPCs [design].
- **Idles and `ForcePlayIdle` / `ForceStopIdle` POV** (`nvforever` idles.rs): kNVSE
  overrides apply to idle clips by the file's name (`clip_path_for`) while leaving actors
  without overrides unchanged [hypothesis: an idle's override stands for it by its name as
  `Rig::clip`'s do]. `ForcePlayIdle` and `ForceStopIdle` accept optional `playerPOV`
  (`1` third-person, `2` first-person) [documented: GECK wiki ForcePlayIdle, ForceStopIdle];
  first-person arm-only idles without `Camera1st` play on the first-person rig without
  locking camera/movement [design].
- **NPCs' conditional paths and posture sets** (anim_paths.rs): an actor with a
  conditional SetActorAnimationPath gets `Game::anim_overrides_now` each frame, the world
  put back, so the replacement comes and goes with its condition; the others keep
  `Game::anim_overrides`. Standing (`mt`), crouched (`sneakmt`), limping (`hurtmt`),
  swimming (`swimmt` / `swim`), and alert (`h2h`) locomotion sets apply matching
  replacements and restore their shared sets when cleared [design].
- **Still not built:** NPCs' weapon-group overrides (attacks, reloads, aims, equips).
