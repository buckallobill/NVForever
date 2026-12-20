# New Vegas Drivables 1.0.2 status queries

- [documented] The author guide describes `DrvGetPassenger` seat indexing as
  "Passenger seats start at 1. Query the driver separately." It describes
  `DrvGetVehicleSpeed` as "Read horizontal speed, including reverse and sideways
  motion." Speed is measured in metres per second. `IsDriving` covers active
  non-living vehicles, including stationary ones. `IsRiding` covers living
  mounts. Engine state reads zero on mounts and human-powered vehicles.
  [New Vegas Drivables author guide](https://into-the-rough.github.io/new-vegas-drivables/modders.html#commands)
- [documented] `DrvGetVehicleHealth`, `DrvGetFuel` and `DrvHasVehicleFault`
  take an optional vehicle argument or a vehicle caller. `IsInVehicle` takes a
  specific vehicle argument. Raw health and rounded condition percentage
  represent separate values. Condition support follows the command guide.
  [New Vegas Drivables author guide](https://into-the-rough.github.io/new-vegas-drivables/modders.html#commands)
- [observed] The operator ran the 1.0.2 probes on 2026-12-04 after a fresh
  `coc GSProspectorSaloonInterior`, in Fallout: New Vegas 1.4.0.525
  (`0x040020D0`), xNVSE 6.4.9 (`0x06040090`), and
  `NewVegasDrivables` 102. The [#5742 probe catalog](https://github.com/LootJunkieAzza/NVForever/blob/a175c2456/tools/capture/jip-probes/drivables102.steps.json)
  records all 20 opcodes. Directly probed non-vehicle results included typed
  zero forms (`00000000`) for `DrvGetPlayerVehicle` and `DrvGetActorVehicle`,
  zero for the probed predicates, vehicle type and passenger count, and
  `-1.0` for speed, health, condition, fuel and capacity.
- [documented] `DrvGetVehicleDriver` and `DrvGetPassenger` have observed
  opcodes in #5742. Their zero-form fallbacks come from the author guide
  and are covered by synthetic tests.
  [New Vegas Drivables author guide](https://into-the-rough.github.io/new-vegas-drivables/modders.html#commands)
- [design] Phase 2 provides read-only queries over the shared per-reference
  `VehicleState` store in `Game::other.drivables.references` (carried across
  `Session` handoffs). Phase 3 (#5745)
  wires the live gameplay writers. One snapshot supplies the
  driver, one-based passenger seats, category, flags, and available telemetry.
  The producer owns seat changes and provides rounded condition, horizontal
  speed, and fuel measurements. Missing telemetry uses the observed
  `-1.0` sentinel. The player and seeded actor placements resolve by their
  own reference IDs so actors sharing a base have independent seats.
- [design] Source scripts and documented CTDA conditions use the catalogue
  signatures. Native bytecode decoding for commands with explicit arguments
  and for the receiver-only `DrvGetActorVehicle` is deferred until a
  permitted capture establishes their encoding.
