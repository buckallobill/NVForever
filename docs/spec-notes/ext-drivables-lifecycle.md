# New Vegas Drivables 1.0.2 lifecycle commands

NewVegasDrivables.dll and plugin implementation source code were not consulted.

- [design] Reload removes dynamic vehicles missing or deleted in the
  restored world, releasing their seats. A retained vehicle loses its
  driver assignment if the dynamic driver is missing or deleted. Reference
  IDs reused after loading an earlier save start without the old vehicle
  condition or seat assignments.
- [documented] The author guide says `DrvSpawnVehicle` can “Spawn a
  registered vehicle base.” Its optional reference supplies position and
  heading. `DrvSetFuel` takes litres up to capacity, and
  `DrvDamageVehicle` takes raw health damage. For `DrvPopTyre`, “Use
  indices 0–5 for wheel slots. -1 punctures all slots.”
  [Drivables author guide](https://into-the-rough.github.io/new-vegas-drivables/modders.html#commands)
- [documented] Fuel and damage amounts are floats. The tyre slot, lock
  value, and restoration Repair requirement are integers. The fault
  message is a string, with an empty string clearing it. The restoration
  component is a MISC base form, and the Repair requirement is 0–100.
  Direct repair and refueling use no inventory supplies. Restoration
  requires a loaded, nearby, unlocked, unoccupied vehicle and consumes the
  configured item on success. The guide lists all 13 commands for scripts
  and the console.
  [Drivables author guide](https://into-the-rough.github.io/new-vegas-drivables/modders.html#commands)
- [documented] `Drv:OnMount` and `Drv:OnDismount` carry the vehicle then
  the actor. `Drv:OnVehicleWrecked` carries the vehicle.
  [Drivables event guide](https://into-the-rough.github.io/new-vegas-drivables/modders.html#events)
- [observed] On 2026-12-04, after a fresh `coc GSProspectorSaloonInterior`
  in Fallout: New Vegas 1.4.0.525 (`0x040020D0`), xNVSE 6.4.9
  (`0x06040090`), and `NewVegasDrivables` 102, the operator captured
  all 13 command opcodes and `SetEventHandler` returned `1.0` for the
  three events. The typed spawn result is a reference. PR #5742 contains
  the opcode and event-registration steps in
  `tools/capture/jip-probes/drivables102.steps.json`.
- [design] This Draft PR provides Phase 3 session-backed lifecycle
  scaffolding. `DrivablesLifecycle::register_base` is the integration hook
  for base forms from the Phase 1 (#5738) pack registry. Each registered
  base receives a lifecycle spec with maximum health, optional fuel capacity,
  and tyre count. The standalone tests seed registrations directly. Newly tracked vehicles start with
  full health and fuel. Recover returns an unoccupied, operable vehicle to
  its initial parking transform. Host restrictions can block direct service
  or recovery. Restoration within 256 game units consumes the configured
  item and clears the fault. Direct repair restores health and tyres.
- [design] The player-facing mount and dismount commands commit a session
  driver seat immediately. The host can use the same seat path for NPC and
  creature references, including seeded LVLN and LVLC placements. Wrecking
  at zero health releases the driver. Notifications use the vehicle as the
  calling reference and run after the state change. Session registrations,
  seats and damage are transient. The spawn uses ordinary game reference
  creation.
- [design] Source and console calls use the documented signatures, including
  the fault string. The registration probes establish command opcodes.
  Native bytecode decoding for argument-bearing commands stays deferred
  until a permitted capture establishes the operand encoding.
