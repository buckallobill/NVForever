# New Vegas Drivables 1.0.2 encounters and races

NewVegasDrivables.dll and plugin implementation source code were not consulted.

- [design] Reload drops wandering driver assignments if either the dynamic
  driver or vehicle is missing or deleted in the restored world. It removes
  missing or deleted dynamic encounter members and releases an encounter if
  its leader is missing or no members remain. References present in the save
  keep their assignments.
- [observed, operator report] On 2026-12-04 after `coc GSProspectorSaloonInterior`,
  Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, and NewVegasDrivables 102
  reported the five opcodes below and `1.0` for each encounter event
  registration. [#5742 probe catalog](https://github.com/LootJunkieAzza/NVForever/blob/a175c24566b189282e531a529a66dbf6b35e7e07/tools/capture/jip-probes/drivables102.steps.json)
- [documented] `DrvAddDriver` can “Spawn a driver at the calling vehicle and start a wandering ride.”
  “Call on the vehicle. The optional argument is an actor base, not an existing actor. If omitted, the traffic driver pool is used.”
  The result is a typed spawned reference, or zero on refusal.
  [DrvAddDriver](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvAddDriver)
- [documented] For `DrvStartEncounter`, “The quest must be running and its script must declare encounter variables. You can test it directly before adding it to DrvEncounters for automatic spawns. A refused spawn shows its reason on screen.”
  It returns a typed leader reference or zero. `DrvGetEncounterAlive` reports
  the number of surviving members.
  [DrvStartEncounter](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvStartEncounter)
  · [DrvGetEncounterAlive](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvGetEncounterAlive)
- [documented] For `DrvStartRace`, “Omitted options use defaults. The opponent argument is a FormList of supported vehicle bases, up to 16 entries. This queues setup rather than confirming the race has begun.”
  For `DrvEndRace`, “Queue the end of the current race.”
  [DrvStartRace](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvStartRace)
  · [DrvEndRace](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvEndRace)
- [documented] `Drv:OnEncounterSpawn` supplies quest and leader;
  `Drv:OnEncounterEnd` supplies quest. “Handlers are flushed on load, so register them again when your game-load initialisation runs.”
  [Events](https://into-the-rough.github.io/new-vegas-drivables/modders.html#events)
- [design] Phase 1 supplies supported vehicle bases. A placed vehicle can
  request a spawned driver, using the existing actor resolver for seeded
  lists. The assignment is immediately available as a wandering ride
  request for Phase 5A to consume. Phase 2 can read occupancy from the
  seat owner, and Phase 3 provides the lifecycle and vehicle availability.
  Live traffic, encounter placement and race world consumers remain pending.
- [design] Encounter specs supply an anchor, member bases and the required
  variable names. A spawn failure queues a corner message. The quest and
  spawned references belong to the ordinary game snapshot, while `Session`
  carries encounter membership, wandering assignments and pending or
  running races across in-session reloads. Fixture-backed tests seed the
  specs, race inputs and vehicle bases and explicitly exercise this handoff.
- [design] Race setup defaults to three laps and leaves omitted vehicle
  assignments for the host. Ending queues one request for a running race
  or cancels queued setup. Repeated requests and idle end requests return
  zero. Source and console accept the documented signatures. Native
  operand decoding remains deferred for commands with arguments.

| [observed] Opcode | Command | [documented] Result |
|---:|---|---|
| `0x42EF` | `DrvAddDriver` | Typed driver reference or zero |
| `0x42F0` | `DrvStartEncounter` | Typed leader reference or zero |
| `0x42F1` | `DrvGetEncounterAlive` | Surviving member count |
| `0x42F6` | `DrvStartRace` | Queued or refused |
| `0x42F7` | `DrvEndRace` | Queued end |
