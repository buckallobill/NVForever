# New Vegas Drivables 1.0.2 Phase 4 horse commands

NewVegasDrivables.dll and plugin implementation source code were not consulted.

- [design] Reload removes dynamic horses missing or deleted in the restored
  world and clears their active selection and mount. A save made after a
  spawn preserves the live horse's session state. Reloading a save from
  before the spawn lets later actors reuse the FormID without inheriting its
  roster entry, name, bond, selection or mount.
- [observed, operator report] The 2026-12-04 run used Fallout: New Vegas
  1.4.0.525, xNVSE 6.4.9, and NewVegasDrivables 102 after
  `coc GSProspectorSaloonInterior`. The [#5742 probe catalog](https://github.com/LootJunkieAzza/NVForever/blob/a175c24566b189282e531a529a66dbf6b35e7e07/tools/capture/jip-probes/drivables102.steps.json)
  records the opcodes below, `DrvGetActiveHorse == 00000000`, and
  `PlayerREF.IsStabled == 0` outside horse mounts.
- [documented] The [author guide](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvGetHorseCommand)
  describes the command result as “0 free, 1 follow, 2 wait, or -1 if invalid.”
  A new follower moves the former follower to wait. In the guide,
  `DrvGetHorseBond` and `DrvGetHorseStamina` return −1 for an invalid horse.
  Stamina reads 100 when disabled.
  [Bond](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvGetHorseBond)
  · [Stamina](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvGetHorseStamina)
- [documented] Trait selection is “0 speed, 1 endurance, 2 nerve.” Ratings
  run from 1 to 5 and invalid queries return −1. Panic reads zero when
  unmounted. [Trait](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvGetHorseTrait)
  · [Panic](https://into-the-rough.github.io/new-vegas-drivables/modders.html#IsHorsePanicking)
- [documented] The name setter takes a string literal or variable, limits
  names to 31 allowed characters, and uses an empty string to restore the
  base name. The bond setter is a development console command. Tack takes
  0 for hidden and 1 for visible. The manure action reports “1 if queued,
  0 if unavailable.” It requires a calm, stationary horse.
  [Name](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvSetHorseName)
  · [Bond setter](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvSetHorseBond)
  · [Tack](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvSetHorseTack)
  · [Manure action](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvHorseCrap)
- [design] Phase 4 state is carried by `Session` across an in-session save reload. Each
  registered horse keeps its own snapshot by placed reference. Seeded
  `LVLN` and `LVLC` resolution validates the actor. Fixture-backed tests
  supply roster, selection, mount, movement, stamina, and panic snapshots.
  Live gameplay roster writers and manure request consumers are pending. The defaults for a new
  snapshot are free, bond 0, traits 3, stamina 100, visible tack, and no
  name override or pending action. The console bond setter clamps finite
  inputs to `0..=100`. Names keep letters, digits, spaces, hyphens and
  apostrophes. The session queues at most one outstanding action per horse.
- [design] Source execution and CTDA use the documented signatures.
  Native decoding for commands with explicit arguments is deferred pending
  a permitted GECK/native bytecode capture.

| Command | [observed] Opcode | [documented] Source operands | [documented] CTDA |
|---|---:|---|---|
| `DrvGetActiveHorse` | `0x430D` | none, typed reference | |
| `IsStabled` | `0x430E` | horse receiver | yes |
| `DrvGetHorseCommand` | `0x430F` | horse receiver | yes |
| `DrvSetHorseCommand` | `0x4310` | horse receiver, command | |
| `DrvGetHorseBond` | `0x4311` | horse receiver | yes |
| `DrvGetHorseTrait` | `0x4312` | horse receiver, trait | yes |
| `DrvGetHorseStamina` | `0x4313` | horse receiver | yes |
| `IsHorsePanicking` | `0x4314` | horse receiver | yes |
| `DrvSetHorseName` | `0x4315` | horse receiver, name | |
| `DrvSetHorseBond` | `0x4317` | horse receiver, percent (console) | |
| `DrvSetHorseTack` | `0x42EE` | value, optional explicit horse | |
| `DrvHorseCrap` | `0x42F9` | optional explicit horse | |
