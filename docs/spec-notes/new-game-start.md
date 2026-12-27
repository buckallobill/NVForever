# Spec note: the new-game start

NVForever's own reading of two public settings. This is not a claim copied from another
program. The game files it cites are the ones the player provides in their own game folder
(`Fallout_default.ini` and the file names in `Data\Video`); none is copied into NVForever.

## Quest

A new game's start quest, when `sCharGenQuest` is not set to something else, is form
`00102037`.

- [observed: `fnvtool esm decode` and `fnvtool script decompile` of FalloutNV.esm] It is the
  quest `VCG00`, and its stage scripts are those of the opening (crates/fnv-game/tests/showoff_quest_imod_events.rs).
- [documented: GECK Wiki, "INI Settings"] `SCharGenQuest` default value is `00102037`.
- [documented: `Fallout_default.ini` in the player's game folder] `SCharGenQuest=00102037`.
- [observed: `fnvtool script decompile`] `00104C1C` is `VCG01`, the quest after the opening, not the
  opening itself.
- [observed: `fnvtool esm decode` of FalloutNV.esm] It has no form `001FFFF8`, the start
  quest Tale of Two Wastelands' install guide gives (`TTW_QUEST` in
  `crates/nvf-launcher/src/start.rs`). The observation is recorded at `not_a_quest` in
  `engine/nvf-play/src/game_start.rs`.
- Without the key, NVForever starts `VCG00` (code: `DEFAULT_CHARGEN_QUEST` in
  `engine/nvf-play/src/game_start.rs`).

## Film

The intro a new game plays is `Data\Video\FNVIntro.bik`. It is the base game's own file,
in the game folder the player provides, not a mod's; NVForever ships no film.

- [hypothesis: observer check 9672-console-tcg-and-opening-film] The film plays before the
  first playable part.
- [observed: a Steam install's `Data\Video`, 2026-11-23] The folder holds `FNVIntro.bik` and
  no other file. It was written with the game's own files (with `FalloutNV.esm`, seconds
  apart), not by a mod.
- A mod can replace that file with its own `Video\FNVIntro.bik`. The game then plays the
  mod's film under the same name, so neither the launcher nor the INI changes (code:
  `open_film` in `engine/nvf-play/src/intro.rs` takes the loose file that wins among the
  data's layers, through `Vfs::loose_path`).
- [documented: `Fallout_default.ini` in the player's game folder; GECK Wiki, "INI Settings"]
  `sIntroMovie` is `Fallout INTRO Vsk.bik`. The `Data\Video` above has no such file.
- [owner, 2026-10-15] Without the key NVForever plays `FNVIntro.bik`, not the original's
  default `Fallout INTRO Vsk.bik`, which is Fallout 3's film; New Vegas does not ship it and
  TTW brings it (the module doc of `engine/nvf-play/src/game_start.rs`).
- [hypothesis] The opening's own call for `FNVIntro.bik` (VCG00 stage 0, a PlayBink) is a
  script's film and plays whatever `sIntroMovie` names, as in the original (same module doc).
- With no `sIntroMovie` line, NVForever plays `video\fnvintro.bik`, and an empty
  `sIntroMovie=` plays no film (code: `DEFAULT_INTRO` and `film_path` in
  `engine/nvf-play/src/game_start.rs`).

## Nothing of the world before the opening hides it (#8457)

From New Game on the main menu until the opening has put its own cover on the screen, the
window shows black, the film, or a loading screen, never the room. This is NVForever's
design, not a claim about the original (there the film is the opening's own PlayBink over a
held game, [documented: GECK wiki PlayBink]; what its first frames show is not recorded
here).

- [observed: player report R-EDVDDB8N in issue #8457, 0.10.0, DLSS DLAA, HDR, Vulkan] The
  room was seen "as it loads each texture in" before the film, and again for about 1.1 s
  after the film was skipped, until `WhiteISFX, MQ08AllBlackedOutISFX` came on.
- [observed 2026-12-19, main e50da1877d, RTX 4070, logs and the window's own screenshots
  (`NVF_PLAY_TEST_INTRO_SHOT`); a cold driver cache by `NVF_PIPELINE_CACHE=0
  NVF_PLAY_TEST_SPIRV_SALT=run`] Before the film: the film's black root was up in the frame
  the menu came down (`intro: black cover up 0 frame(s)`), but one frame later the world's
  camera came back on and its interface needed a pipeline of its own format, asked for then
  (`pipeline 131 asked: ui_pipeline`) and compiled 5.0 and 6.3 s later behind the room's
  pipelines (0.84 s with the driver's cache warm). Until then the window showed the world's
  view with no interface over it: the screenshots 0.25 s and 3 s into the film are the
  view's flat clear colour. On this machine the room's meshes were no faster than the
  interface, so the room itself was not in those two pictures; the report's machine drew
  it. After the skip: `intro: the opening begins` came 0.07 and 0.2 s before `image space
  modifiers on the screen: WhiteISFX, MQ08AllBlackedOutISFX`, with the black taken down in
  the frame of the first.
- [design] The rules (`engine/nvf-play/src/intro.rs` module notes; `engine/nvforever/src/
  cover_audit.rs`, `menu_view.rs`, `imagespace.rs` `hidden_text`):
  1. The interface pipelines of every format a view can have are asked for at start-up, and
     the main menu's own camera keeps drawing the interface (the film on it) until they are
     compiled, at most 10 s; only then does the world's camera come on.
  2. The film's black root is the cover from New Game on: when the film is over its picture
     is taken off and the root stays. With no film (`sIntroMovie=` empty, a file that cannot
     play) a black is put up in the frame the menu comes down.
  3. Once the room's pipelines are ready the game runs under the black, and the black comes
     down when the grade has hidden the world for two frames: a fade of any colour that
     covers the whole picture, or a black screen. In the base game that is the opening's
     white over black (image-modifiers.md, "After the intro film"). The engine's own white
     before the scripts have started does not count: it ends as they start.
  4. An opening that never hides the world loses the black after 5 s of running game (the
     pause menu's time is not counted), with a warning in the log.
- The log says what happened, and the smoke scenarios `new-game-cover-*` read it: `intro:
  first picture … uncovered in 0`, `intro: black cover down <s> s after the opening began:
  the world is hidden by a fade over the whole picture (WhiteISFX, MQ08AllBlackedOutISFX);
  world view drawn in <n> frame(s) since New Game, uncovered in 0`, `intro: cover audit: …`.
  "Uncovered" is counted in the render world: a frame in which a 3D camera drew to the
  window and the cover's node was not among the interface items drawn over it, or was
  there with its pipeline not compiled. It is a count of what was handed to the GPU, not a
  reading of the window's pixels.

## What TTW off writes

TTW off sets the fields to `00102037` and `FNVIntro.bik`, with "No intro film" off. Save
writes those two lines into the home's ini. A missing key still means the same opening,
so the written lines match a fresh game (code: `GameStart::parse` in
`engine/nvf-play/src/game_start.rs` reads those values as quest `00102037` and film
`video\fnvintro.bik`).

## TTW's lines left in (#3229)

- Since #3229, New Game with a `sCharGenQuest` that names no quest of the load order (TTW's
  `001FFFF8` with TTW off or removed) starts VCG00 instead, logs it and shows a corner message
  naming the setting (code: `not_a_quest` and `fallback_notice` in
  `engine/nvf-play/src/game_start.rs`).
- #3229 asked the launcher to clear or flag those lines. The card flags them
  (`start::ttw_missing` in `crates/nvf-launcher/src/start.rs`), and TTW off clears them in
  one step: it writes the base game's two values above over TTW's.

## A co-op guest's game (#9353)

- A co-op guest's game, or one the host is welcoming, never starts the start quest, whatever
  `sCharGenQuest` names [design: a guest plays the host's world with a character of its own].
  The NewGame event still runs (code: `opening_starts` in `engine/nvf-play/src/script.rs`).
- Why it matters: split screen's player 2 opens on its main menu over a held new game, joins
  the host's lobby there, and gets a copy of the host's `NVForever.ini`. Its scripts run under
  that menu while the host plays. With TTW's `001FFFF8`, TTW's start quest moved player 2 to
  TTW's start and opened its message boxes over the character picker [observed:
  TaleOfTwoWastelands.esm with the TTW masters, player 2's run log, 2026-12-21].
