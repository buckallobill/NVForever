# Tracked vehicles and rotating nodes in API 0.4

Declare `vehicles.control` and API 0.4. For Luau, include the permission in
`script-permissions` too. Feature-detect `vehicles.get_track_speeds` and
`vehicles.set_pivot_target` before registering content that needs them.
The Rust SDK exposes `nvforever_codemod::v04::vehicle_motion` under feature
`v04`. The WIT interface is `nvforever:api/vehicle-motion@0.4.0`.

## Drive

Pass `drive_kind = "tracked"` to Luau's `vehicles.define_vehicle`. Rust calls
`vehicle_motion::define_tracked(&spec)` with a `v02::vehicles::VehicleSpec`.
Its legacy drive-kind field is ignored. Registration, spawning, ownership,
power, controls, seats, damage and persistence use the usual vehicle paths.

Use four to eight suspension samples in `wheels`. Each side must have two
or more mounts separated longitudinally by more than one game unit.
Keep the rows symmetric. Vehicle +X is right, +Y forward and +Z up.
Zero lateral offset is invalid. Each sample casts down along the suspension
and uses its radius, travel, stiffness, damping and grip. All are driven and
fixed straight. Divide the static weight across the samples when selecting
stiffness. For example a 900 kg vehicle with six samples and 0.1 m sag
needs roughly 14,715 N/m per sample.

```lua
local wheels = {}
for _, x in ipairs({-52, 52}) do
    for _, y in ipairs({-80, 0, 80}) do
        table.insert(wheels, {
            mount = {x=x, y=y, z=33}, radius=20, travel=20,
            stiffness=14715, damping=2300, grip=1.2,
            driven=true, steerable=false, max_steer_rad=0
        })
    end
end
assert(vehicles.define_vehicle({
    vehicle_key="crawler", name="Crawler", asset="assets/crawler.glb",
    drive_kind="tracked", mass=900, wheels=wheels,
    half_extents={x=60,y=105,z=25}, com_offset={x=0,y=0,z=52},
    seats={{role="driver",local_pos={x=0,y=0,z=70},exit_offset={x=110,y=0,z=15}}}
}))
```

Use the normal signed throttle and steer inputs. Positive steering drives
the left track faster. Holding steering at zero throttle counter-rotates
the tracks. Steering reduces lateral grip to allow the hull to skid.
Propulsion is traction limited at the contacts, with no free-space yaw motor.

`get_track_speeds(handle)` returns `{left, right}` in signed game units per
second. These are measured chassis speeds at the track rows, including yaw.
For a wheel of radius R game units, integrate `-speed * dt / R` radians about
+X. The host has physics telemetry. Guests can use replicated nodes for display.

`get_steering(handle)` returns the steering the driver gives the vehicle, from
-1 to 1 and positive to the right, whichever player drives it. It is 0 with
nobody at the wheel. Use it to turn the front wheels and the steering wheel of a
vehicle another player drives. In co-op `get_vehicle_state(handle).wheels` holds
each wheel's `travel`, `spin_rad`, `slip`, `grounded` and `contact_pos` on a
guest too. A wheel's `surface` always reads road there.

## Hands on the wheel

Whoever sits in seat 0 holds the model's `grip_l` and `grip_r` nodes: the local
player, another player, a companion or an NPC. Put each at the middle of the
palm on the rim, under the steering wheel's node, and they go round with it. A
model without them, or with one, leaves the other arm to the sitting pose. A
grip out of reach is reached for: the back comes forward and the arms do not
stretch. A mod that poses the arms itself (`motion`) keeps them.

`set_grips(handle, { turn = true, open_l = 0, open_r = 0 })` says how the hands
hold them. With `turn` a palm turns as far as its node has turned from where
the model has it, up to 112 degrees, shared between wrist and forearm. Past 135 it
eases back and is straight again at 180. At rest it is as without it. `open_l` and `open_r` go from 0, fingers
closed, to 1, straight. A change takes 0.08 seconds, and a value stays until
the next call. `nil` gives
the hands back. Each is off unless a mod sets it, and nothing is sent: in co-op
every player's mod sets it for the vehicles it draws, from `get_steering`.

To move a hand to another place on the rim, open it, move its node there with
`set_part_transform`, lifted off the rim on the way, and close it. Turn the node
back towards its place in the model as it goes, or the palm stays turned.

## What it is struck as

`set_hit_material("key", "metal")`, after `define_vehicle`, has shots, blows and blasts
show the game's metal effect and sound on every vehicle of that key, and no decal.
Without it they show dirt. The names are in `docs/codemods/api-0.4.md`.

## Pivots

Put an identity-oriented named glTF node at each hinge and put the geometry
under it at its rest offset. Nest pitch beneath yaw for a two-axis mount.
Define the model's forward direction and scale with `set_model_transform`.
Use `attach_prop` with `part` equal to the hinge name. The prop's local
transform is in the node's glTF coordinates. Subtract the pivot origin once
for a centered prop supplied in chassis space.

```lua
local actual = vehicles.set_pivot_target(h, "platform", {
    pitch=false, lower=-math.pi, upper=math.pi, rate=0.75, target=yaw
})
vehicles.set_pivot_target(h, "boom", {
    pitch=true, lower=-0.2, upper=0.7, rate=0.4, target=elevation
})
```

Rust uses `vehicle_motion::set_pivot_target(handle, node, PivotTarget { ... })`.
The return value is the last committed angle, useful for muzzle calculations.
The target is clamped and retained until replaced. The engine advances it
once per simulation update. Angles are radians, yaw around vehicle +Z and pitch
around +X. The rate is positive and at most 500 rad/s. Supply finite ordered
limits within ±1000 radians spanning at most one revolution. A full turn takes
the shortest path across the seam. Use distinct names of 1–44 UTF-8 bytes,
up to 16 pivots within the 64 vehicle part overrides. Avoid driving the same
node with `set_part_transform`. Nodes must exist in the loaded asset.

Only the host sets targets. For remote input use `remote_seat(handle, peer)`
on the host with the authenticated message sender. It returns a zero-based
seat or no seat. Validate the seat and requested angles before acting.
Vehicle snapshots carry optional local rotations, including on late join.
Long records send the rotations separately on the same host-only vehicle
channel. Vehicles without pivots retain their original packet layout.
Both peers need the updated engine and matching mod assets. Only rotations
replicate here. Create the matching props on each peer using shared mod state.
Pivots live with their vehicle instance. Reapply desired targets after respawn.
## Passenger stations

When another player drives and an outdoor load door is within reach, the passenger
can hold Activate for half a second to get out. The prompt reads “Hold to Get Out”
unless the mod hides the vehicle prompt. A tap leaves the passenger seated. Only
the driver can take the vehicle through the door. Away from the gate the mod
handles Activate as usual.

Use `vehicles.local_seat(handle)` to read the confirmed zero-based local seat
on either peer. A pending mount can return nil. On the host, check each remote
request against `vehicles.remote_seat(handle, sender_peer)`. Tracked co-op
vehicles use proximity across all rows when players board.

`vehicles.set_passenger_pose(handle, seat, offset, yaw_node)` changes the live
passenger position without releasing the seat or changing its exit. Use a
passenger seat with no authored seat marker, since markers take precedence.
Supply chassis-local game units, at most 1024 per component. A named root
pivot rotates the offset around the chassis origin. An empty name or absent
rotation uses the offset unchanged. The result is the rotated local position
for the camera. Repeat each update for a moving pivot. Restore the definition
offset with an empty name on release, including disconnect and ejection.
The pose is local to each instance. Replicate the host's station assignment
via mod state and apply it on every peer. Only the host should spawn damage.
Rust exposes both functions through `vehicle_motion`.

### A seat that faces another way

People sit facing forward along the vehicle. A model can turn them: an empty node named
`seat_driver_facing`, `seat_passenger_facing`, `seat_rear_l_facing` or `seat_rear_r_facing`
(seats 0 to 3) gives the way that seat's body faces by its own rotation, whatever its place.
Leave it unturned for forward, or turn it a quarter about the up axis for a bench along the
hull. Under a pivot, such as a turret, it turns with the pivot. The seat's place, exit and
keys stay measured along the vehicle. Nothing changes for a model without such a node.

## Getting in and out by keys

`vehicles.set_seat_motion(handle, seat, entering, motion)` says how a body gets into (`true`)
or out of (`false`) one seat of a declared vehicle, or of a ride mesh of the mod's own (seat 0
drives, 1 rides behind). Without it, or with no `motion`, the seat
keeps its built-in way (its model's `seat_motion:` marker, or none).

A motion is a `duration` in seconds (0.1 to 10) and up to 128 `keys`. Each key names a `part`,
a `time`, an `anchor` and `x, y, z` in game units, right, forward and up along the vehicle:

| Part | Meaning |
|---|---|
| `hips`, `head`, `left-hand`, `right-hand`, `left-foot`, `right-foot` | where that joint is |
| `turn` | `x` is how far the body has turned from its standing pose to its seated one, 0 to 1; `y` turns it that many degrees further left on the way |
| `door` | `x` is how far open the seat's door is, 0 to 1 |

| Anchor | `x, y, z` start from |
|---|---|
| `vehicle` | the vehicle's origin (when left out) |
| `standing`, `seated` | the same joint in the body's real standing or seated pose |
| `door` | the vehicle's origin with the door shut; the door carries the point as it opens |
| `body` | where the moving body itself has the joint: an arm that just hangs along |

- Parts pass smoothly through their keys. Two keys in one place hold the part still between
  them, which plants a foot. `lift` raises the way from the key before.
- A ride mesh can be got on from either side: write the keys for someone on its left, and
  whoever stands on the right gets their mirror image.
- A part starts and ends in the two real poses, so leave the first or last key out for that.
- Arms and legs keep their length: a hand or foot that cannot reach a key stops short of it, so
  bring the hips along. The back bends to bring the head to its keys.
- Keys for one part must go forward in time.
- Companions and followers get in by themselves. They take no seat of a vehicle with a way into a back
  seat whose getting in opens the `door` less than half (say because a wall stops it), and look for
  another. A way into such a seat whose `door` keys all say 0 is shut for now, such as a ramp that is still up: they
  walk to it and wait there until the mod sets the way in again without them.
- The door shuts by itself at the end. A `door` key at the very end of getting in leaves it that far
  open for as long as the seat is taken, like a hatch the driver looks out of.

`vehicles.set_passenger_pose` can put a seat somewhere else while a body sits in it, such as from
a deck to a gun. Set at least 21 units (0.3 m) away in one call, with an entering motion on that
seat and the vehicle standing, the body goes there by those keys: `standing` is then the pose it
left. Give the keys for that way before the call, and the seat's usual ones again when it is over.
Smaller changes, such as a seat on a turning turret, move the body as they always did.

`vehicles.set_seat_exits(handle, seat, exits)` gives a seat of a declared vehicle its own places
to get out, for when the usual one does not do, such as a car on its roof or side. Up to 8, tried
in order; the first with walkable ground, room for a person and nothing solid on the way is taken.
Without it, or with no list, the seat keeps its `exit_offset` and way out. Each exit has:

| Field | Meaning |
|---|---|
| `pos` | where the feet go, from the vehicle's origin, along the vehicle like the keys |
| `through` | nothing solid may stand between this point and `pos` (a wall beside the door); left out, only the place itself counts |
| `motion` | the way there, as for `set_seat_motion`; left out, the seat's usual way out is drawn |
| `body` | `{time, front, up}` keys: which way the hips face and which way the back goes up from them, as directions along the vehicle |
| `door` | the seat whose door the way goes through and its `door` keys move, such as the one on the upper side; left out, the seat's own |

With `body` keys the hips go from the seated pose through those turns to the standing one, so a
body can hang upside down, crawl and stand up; keep neighbours under a third of a turn apart. The
`turn` part then only mixes the bones of the two poses. Knees and elbows bend by the body's own up.
Give the head, hands and feet keys too, with the `body` anchor where they just go along: a part
without keys still goes straight from the one pose to the other, and bends the body after it.
Let all of a seat's exits begin alike for the first 0.2 s: another player's body may reach its new
place that much later, and only then is it known which exit they took. A `door` key at the very
end leaves the door open until the seat's exits are taken back; without one it shuts. If no exit is
free, the usual places are tried, and then the top of the vehicle: nobody stays shut in, and the
body goes there without your motion. Set the exits on every side,
and give the seat its own back once the vehicle is upright.

The motion is worked out for each drawn frame, for every player's body on this screen. It is not
sent: run the same mod on every side, and set it again after a vehicle respawns. It only draws;
who sits where, the walk to the door and the exit point stay as they are. A hit, a move of the
vehicle or a cancelled seat breaks it off as before.

## Throwing someone out

`vehicles.throw_actor(handle, actor, velocity, spin)` takes whoever sits in a declared vehicle out
of it as a ragdoll: a dive from a moving car, an ejector seat. `velocity` is in the world, units a
second, at most 5000; `spin`, if given, is a world axis times radians a second, at most 12.
For a dive give the vehicle's own velocity and some more sideways and up.

- The body starts in its seated pose, moved sideways clear of the vehicle. The player's camera
  follows it, and they get up by themselves once it has almost stopped.
- It goes to the side `velocity` leads to against the vehicle, or the seat's own. If something
  solid is in the way there and nobody else is in the vehicle, it goes to the other side with the
  sideways part turned round. The call returns the velocity used.
- It returns `nil` and why, and nobody moves, when both sides are blocked, when `actor` does not
  sit there, or when the vehicle is going through a door.
- The seat's own door flies open and shuts again.
- It does no damage and leaves the vehicle's controls alone: both are the mod's to decide.
- In co-op the host decides. A guest's mod throws only its own player; the host looks at the sides
  again and, if the way is shut by then, lets them out as usual. Throwing anyone but the player
  also needs `physics.write`.
- A player who cannot be knocked down (god mode, if set so) gets out as usual.

## Answering Activate on a ride

A ride mesh (a mesh with a `rider` node) is mounted by the engine on Activate. A mod that
wants to do something first, such as walk the player to its side, holds the press:

- `vehicles.hold_use(handle, true)` sends the local player's Activate on that ride to the
  mod. The prompt, getting off and every other ride stay the engine's. `false` gives it back.
- `vehicles.get_use(handle)` is `idle`, `pressed`, `asked`, `seated` or `refused`. Read it
  every tick while it is `pressed`. A press left unread for half a second (a mod that failed)
  or pressed again mounts as if it were not held. To drop a press, hold again.
- `vehicles.seat_player(handle, seat)` seats the local player as Activate would, theft
  included. Leave `seat` out for the seat Activate would give. It is `refused` when the seat
  is taken or the player is too far, dead, held or already seated. A co-op guest's mod asks
  the host (`asked`), who gives the seat. The host player gets seat 1, behind, only by asking
  for it, on the mod's own ride, while a guest drives it and the seat is free. They get off
  when that guest does, and a crash throws them as it throws the guest. Behind another
  player, host or guest, Activate gets off only up to a walking pace.
- `vehicles.get_ride_place(handle)` is where a held ride stands on this side now: ground
  point, heading and seat points, front first.
- `vehicles.get_ride_rotation(handle)` is how it lies there, `{ x, y, z, w }`. A declared
  vehicle has its own in `get_state`.
- `vehicles.set_ride_rise(handle, { wait = 0.3, time = 0.8 })` stands a ride that lies on the
  ground up over `time` seconds, after `wait`, when the local player gets on. It takes no
  controls until it is up. `nil`, and any ride left alone, is upright at once.

On a declared vehicle `seat_player` is `mount_actor` for the player, and Activate is the
mod's already. Unused, none of this changes anything.
