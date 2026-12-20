# New Vegas Drivables 1.0.2 NPC rides and routes

NewVegasDrivables.dll and plugin implementation source code were not consulted.

- [design] When a save is loaded, drop ride requests if their dynamic vehicle,
  driver, destination or chase target is missing or deleted in the restored
  world. Drop cached vehicle, seat occupancy and stopped motion records for
  missing dynamic vehicles.
- [design] Route and mark string operands use a declared string variable's
  value when one is supplied. Otherwise a bare name is literal text, even
  when it also names an axis or a form. Quoted names stay literal.
- [observed, operator report] On 2026-12-04 after `coc GSProspectorSaloonInterior`,
  Fallout: New Vegas 1.4.0.525, xNVSE 6.4.9, and NewVegasDrivables 102
  reported the opcodes below. Each of the five events registered with
  result `1.0`. [#5742 probe catalog](https://github.com/LootJunkieAzza/NVForever/blob/a175c24566b189282e531a529a66dbf6b35e7e07/tools/capture/jip-probes/drivables102.steps.json)
- [documented] The guide describes `DrvStartRide` as “Start an NPC following a route, or wandering if the route is omitted.”
  “The route is a name, read from Data\config\drivables\routes\<name>.txt, the file DrvRecordRoute writes. Starting a ride that is already running reroutes it. Acceptance may queue a ride while its model loads.”
  `DrvStartRideTo` uses a placed reference and queues a request. A chase
  can target a vehicle or an actor. [NPC driving commands](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvStartRide)
- [documented] Ride states are `0` none, `1` pending, `2` route, `3` wander,
  `4` destination and `5` chasing. Cruise speed is in metres per second.
  Active rides accept a speed and an aggression override; initial aggression is `1.0`.
  [Ride state](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvGetRideState)
- [documented] “Seat 0 or no seat takes the first free passenger seat. With no vehicle named, the calling reference is used.”
  A mark with no wait passes immediately; a positive wait is timed; a negative
  wait requires `DrvContinueRide`. The continue command uses its explicit
  vehicle, then its caller, then the ride carrying the player.
  [Passenger seats](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvSeatPlayer)
  · [Route marks](https://into-the-rough.github.io/new-vegas-drivables/modders.html#DrvMarkRoute)
- [documented] “Handlers are flushed on load, so register them again when your game-load initialisation runs.”
  The guide lists the event payloads below. End reasons are `0` arrived,
  `1` aborted, `2` stopped, `3` driver lost, `4` wrecked, `5` handover,
  `6` world reset and `7` robbed. [Events](https://into-the-rough.github.io/new-vegas-drivables/modders.html#events)
- [design] `Session` carries the ride requests, settings, passenger
  reservations, route cursor, waypoint wait, and recording samples.
  A reroute preserves the driver and seat and resets the waypoint cursor.
  Route names are case-insensitive single names. The recording tests use
  in-memory route samples. Host disk reads and writes are pending VFS integration.
- [design] Phase 1 supplies registered vehicles, Phase 2 reads occupancy
  snapshots, and Phase 3 owns vehicle availability, seat ownership and
  lifecycle transitions. The placed actor resolver handles seeded `LVLN` and
  `LVLC` driver references. Host hooks activate rides, advance route marks,
  finish rides and publish seat changes. Live gameplay and world physics
  are pending engine wiring. Tests supply these transitions through fixtures.
- [design] Opcode discovery preserves the source and console signatures.
  Native decoding of all 13 commands stays deferred pending an operand capture.

| [observed] Opcode | Command | [documented] Result |
|---:|---|---|
| `0x42D8` | `DrvStartRide` | Accepted or refused |
| `0x42D9` | `DrvStartRideTo` | Accepted or refused |
| `0x42DA` | `DrvStartChase` | Accepted or refused |
| `0x42DB` | `DrvStopRide` | Stopped or refused |
| `0x42DC` | `DrvGetRideState` | Ride state code |
| `0x42DD` | `DrvGetRideDriver` | Typed reference or zero |
| `0x42DE` | `DrvGetRideTarget` | Typed reference or zero |
| `0x42DF` | `DrvSetRideSpeed` | Updated or refused |
| `0x42E0` | `DrvSetRideAggression` | Updated or refused |
| `0x40EC` | `DrvSeatPlayer` | Seat taken or waiting, or refused |
| `0x40ED` | `DrvRecordRoute` | Starts with 1 or returns the point count |
| `0x40EE` | `DrvMarkRoute` | Marked or refused |
| `0x40EF` | `DrvContinueRide` | Released at a mark or refused |

| Event | [documented] Payload |
|---|---|
| `Drv:OnRideEnd` | vehicle, driver, reason |
| `Drv:OnRideArrive` | vehicle, driver |
| `Drv:OnRideWaypoint` | vehicle, driver, mark name, stands |
| `Drv:OnPassengerEnter` | vehicle, actor |
| `Drv:OnPassengerExit` | vehicle, actor |
