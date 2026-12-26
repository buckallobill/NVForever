# Co-op: what an actor does, shown as its own game shows it

The host runs the world and each guest draws it ([coop-networking](coop-networking.md)). An
actor's place and stance reach the guests in its pose (`nvf_coop::repl::ActorPose`), its slow
state on the reliable stream (`repl::Value`), and a player's in its state
(`net::PlayerState`). This note is about what goes with them so that an animation is the same
one on every screen. Everything here is [design]: co-op is NVForever's own.

## The lane (feature 6398, optional)

`engine/nvf-coop/features/actor-acts.wire`, codec in `engine/nvf-coop/src/acts.rs`. The pose
and state records are fixed and `npc_flag` has no bit left, so what an actor did goes beside
them, as short records on an optional kind 32 lane ([coop-net-core](coop-net-core.md)):

- An act is who did it (an NPC's reference or a player's id), its count, and what it was.
- Each act has a tag and a length. A build skips a tag it does not know, so another kind of
  act (a flinch, a stance, a killing blow) is a new tag and not a new revision.
- A packet goes three times (`net::COPIES`) and each act is taken once, by its count. An
  attack or a reload is not resent: the counts in the pose and state say that there was an
  attack.
- The host tells a guest what the NPCs near it did, before the poses that count it. A guest
  tells only its own player's attacks (`acts::check`), and the host's network passes them on
  at once, as it does the state that counts them.
- **A peer without the lane** is sent nothing and hears nothing new. It plays a plain attack
  for each new count, as before the lane.

## Attacks and reloads (#6398)

| Tag | Act | What it says |
|---|---|---|
| 1 | attack | Its kind (`net::attack`: a shot, a swing, a power attack and its direction); for a swing its attack group (the weapon's own, AttackRight, AttackLeft, Attack3 to Attack9) and its `_a` or `_b` form; for an actor whose attack clips go in turn (a creature), which one it began with |
| 2 | reload | Whether it is one more round of a weapon loaded round by round |

- The host takes the rolls: the form, and right or left after a blank `a:` text key, are
  decided once and told. Each game rolled its own before.
- A creature's attack clips go in turn (`attack_anims.rs`), and each game kept its own turn,
  so a guest that came later, or missed one, stayed a clip off. The copy now starts at the
  host's turn (`SwingPick::turn`). An attack only counted leaves the copy's own turn alone.
- The host tells an attack one frame after `npc_combat` asked for it: `attack_anims` has then
  started it and knows the turn. The count waits with it.
- The copy plays what it is told in the host's order, one a frame, and each attack once,
  whether it is told or its pose counts it first. An attack counted and not told (a lost
  packet) is a plain one.
- What is told ahead of the state it needs waits for it, up to a second: its first pose, the
  weapon to be out, and a weapon of the right kind (it goes on the reliable stream). It never
  plays with another kind.
- The host's stream starting again starts the counts again, from its first pose after that.
- A player's shots, power attacks and reloads are in its state already; the lane adds which
  swing it was, from the clip its own game played.

## Swimming and in the air (#6407)

| Tag | Act | What it says |
|---|---|---|
| 3 | moves | How the NPC moves from now on: swimming, in the air, or neither |

- The host tells what its own drawn copy does (`Locomotion::swimming`, `Locomotion::in_air`),
  so an NPC standing on the bed of a lake stands on the guest's screen too. A dead or
  knocked-down body does neither.
- This is a state and not an event, so its count goes up when it changes, and the host tells
  it again each second while it lasts and for three seconds after the NPC walks again. A guest
  that comes near later hears it then. An NPC that only walks is told nothing of.
  A copy told nothing for four seconds walks: its host's game started again, or the news that
  it ended was lost.
- A guest has no physics body for the host's NPCs, so its own water and air checks never
  answer for them. A swimmer goes into `swimming::Swimmers`, as another player does, and one
  in the air plays the jump clips (`nav::Who::air`), with the take-off and landing sounds.
- The copy is drawn a little behind the newest pose, so it takes the change at the moment it
  is drawn at: it leaves the ground as its pose does.
- An NPC near a guest and not drawn on the host is told as walking.
- The other players' copies already swim and jump by their state (`more_flag::SWIMMING`,
  `flag::AIR`).

## Hit reactions and a limp (#6408)

| Tag | Act | What it says |
|---|---|---|
| 4 | reacts | A hit reaction began, and its hit location (the torso's for a broken guard) |
| 5 | limps | Whether the actor limps on a crippled leg from now on |

- The host decides which hits stagger (`deaths.rs`): it knows the limbs and the guard. It tells
  each reaction it began, its NPCs' to the guests near them and a player's stand-in's to every
  other guest. The copy plays it as a forced one, so the stagger rule is not asked twice; one whose body is
  still loading waits for it, a second at most. A
  player's own body is left to that player's game.
- A limp is a state, told as swimming is. The host tells its NPCs', and each player's game its
  own player's (`acts::check` lets a guest tell that). `limping::RemoteLimps` overrides this
  game's own limb conditions for those actors; one nothing was told of is left to them, as
  before the lane.
- A copy is not slowed by its leg here: it moves as fast as its pose does.

## A killed NPC (#6406)

| Tag | Act | What it says |
|---|---|---|
| 6 | dies | A blow killed it: its hit location, and the shove its body took (point and change of velocity, whole game units) |

- That it is dead goes on the reliable stream as before. This says of what: the copy's death is
  given the blow's hit location, and its body the shove once it falls as a ragdoll, waiting up
  to two seconds for it. The shoves of one frame (a shotgun's pellets) go as one, at
  the middle of where they struck. The kill is told once more 0.15 s later, for a burst of
  loss, and a body the guest's own shot shoved as it lay is not shoved for it again.
- The two games' ragdolls still fall by their own physics from slightly different poses, so
  the body lands about the same way and not in the same spot; where it comes to rest is told
  as before (`corpses_out`).
- A guest moves a body that died in sight to the host's place only while nobody there sees it
  (`replication::corpses_in`): where it lies and where it goes both out of every camera's view
  for half a second, and the body not being looted. One the guest carried stays where it was
  put down until the host's body moves: the host is not told of a carried body, so each game
  has it in its own place then. A piece shot off on the guest stays where it lies, and a body
  in other pieces than the host's stays as it fell. One drawn dead, or drawn alive for less
  than a second, is put in the host's pose at once.
- A death with no blow on the body (a script's, a poison's, a blast's) is told nothing more
  of. A blast strikes no one part of the body, and this engine does not throw somebody the
  blast itself kills, on the host either, so the body drops where it stood in both games. An
  NPC that a blast knocks down and does not kill is #9904.

## Knockdowns that throw

| Tag | Act | What it says |
|---|---|---|
| 7 | thrown | The velocity a knockdown gave the NPC's body, in whole game units a second along each axis |

- Whether an NPC lies is its pose's to say (`npc_flag::KNOCKED`), and each game lets the
  body fall itself. Without the velocity the copy fell where it stood and slid to the host's
  place as it got up.
- The host notes each velocity where the rules lay an actor down (`Game::take_throws`), so a
  blast, `PushActorAway`, a swinging trap and a perk's knockdown all go the same way, and a
  push on one that lies already too. It notes nothing without a guest. The players' own bodies
  are left out.
- The throw and the lying state come in either order. Told first, the throw waits up to a
  second for the fall and goes with it. Told after the fall began, it is given to the whole
  body. A copy whose fall had its throw, or that has lain longer than that second, is pushed
  as the host pushes a body that lies. A throw still waiting when the NPC is seen to get up
  is dropped: it was of the fall that is over.
- A throw knocks nobody down, and is not for the dead: an actor that one script pushes and
  kills (`PushActorAway`, then `KillActor`) is thrown as it dies on the host only, as before
  there was a throw to tell. Lost, or told by nobody (a host without
  the tag), the copy falls where it stands and gets up at the host's place, as before. The two
  falls may differ a little even so; the next section brings them together.
- This engine gives no throw to somebody a blast kills, in single player or in co-op, so there
  is none to tell.

## Where it lies (#9971)

[design] The host sends the pelvis position and rotation and, when available, the chest
rotation. Both games run their own ragdolls.

| Tag | Act | What it says |
|---|---|---|
| 8 | lies | Position of the first ragdoll body, a person's pelvis (three `f32`), pelvis and chest rotations (a quaternion of four `i16` each, as in `repl::PoseBone`), and one byte of flags for rest (1), chest present (2), face up or down (4, 8) and left side up or down (16, 32) |

29 bytes, 38 with the act's head. A place that is not finite or past 4,000,000 units, a turn
that is no unit quaternion, both sides of a pair, a set bit nobody uses or a chest that is not
said to be there makes the packet invalid. The extension body holds up to 1,024 bytes, so 26 of
these go in one.

- **Told.** While the body moves the host aims for 10 Hz, sending one copy with a new count
  each time. The frame rate and replication ticks can make that 8 Hz at 32 frames/s. The
  next sample replaces a lost one. At rest it is a state like swimming: one count for as long as
  nothing changes, told three times at once and again every second, so a guest that comes later
  has it too. Once more as it gets up, from where. The dead are told by their whole pose
  (`replication::corpses_out`).
- **Steered.** A guest pulls its own falling ragdoll there ([ragdoll](../spec-notes/ragdoll.md),
  "Steering"), from the moment it has its throw, or 0.1 s into a fall without one. What is told
  is a little old, so it is compared with where the guest's own body was 0.1 s ago, and that gap
  is added to where the body is now: two equal falls have no gap. Told nothing for 0.2 s, it
  falls on by itself. A rest sample lasts up to 4 s. Samples arriving together are spaced
  back in time so the newest is at most 0.1 s ahead. Another shove cancels the old rest
  target and local comparison history, keeping new movement already heard.
- **Lying in sight it is left as it lies.** Out of every camera's view for half a second, and
  not looked through, a body more than 10 units or 15° from the host's is moved there as one
  piece. One that lay before the guest came can be moved at once. A whole pose takes
  precedence and has no distance threshold. Both placements wait while the body is looted.
  A whole pose may precede the first knockdown by up to a second. A rise clears pending
  poses. After a rise or repeat push, a tracked copy checks an ambiguous whole pose against
  the new resting pelvis within the same 10 units and 15° when the host sends this tag.
  A death has its own whole pose.
- **Getting up** it starts where it lies here and on the side it lies on here: the clip has to
  fit the body on the screen. The way to the host's place and heading goes over the last 60 % of
  the clip, when it rises. The turn continues in the same direction across a half turn.
  More than 256 units away horizontally or at least 48 units away vertically, it goes
  straight to the host's place once that part of the clip starts.
- The log of a guest says at each get-up how far off the body lay, how it was turned, and which
  side was up in both games.
- **A peer without the tag** skips it. One without the lane is sent no acts. The falling copy
  gets no steering from this tag. Whole resting poses still travel on the reliable stream.

## A player's fall

[design] Feature 5983 revision 1 is optional per link. Tags 1–8 on 6398
stay unchanged. Kind 32 on 5983 starts with a byte selecting the body.
For 255, send a challenge and nonce (u64 each) and generation (u32).
A guest asks with a fresh challenge, its session nonce and generation zero.
The host echoes the challenge with its own random nonce and the assigned
generation. Until answered, retry the request and send pings in place of
state. The lobby admission token stays private to the handshake.

[design] A new occupant or a recognized restart advances the generation.
A repeated Hello retains it. A different guest process reusing both token
and address must return the offered generation in a valid state or act
before displacing the active one. A host change invalidates every old stream.

[observed: net.rs, decode] The core state reader rejects extra bytes.
[design] For byte 0, send the 16-byte identity below followed by the
kind-4 fields starting at the player id. Zero in the fall number means
no ordinary knockdown, including during revival, death or loading.
A plain state never authorizes a shove. Older links keep the core packet.
The host supplies the generation even when relaying an older guest's state,
with no fall number. Within a generation, take only newer state sequences.
A new generation retires the previous puppet even if the goodbye was lost.

[design] Byte 1 is the act count. The two acts travel singly on 5983
under the usual rate, size and ownership checks. Relay the owner's counts unchanged. Compare counts per
fall and tag, independently of reliable stream resets. Only the exact fall
in the latest lying state can use a queued act, including one heard before
the roster. A new lying state can name a different fall even without a
standing sample in between.

| Tag | After the player and wrapping count |
|---|---|
| 9 | Host run (u64), slot generation and fall number (u32 each), place, 0 for launch or 1 for a further push, then three signed 16-bit velocities in whole game units per second |
| 10 | Same identity and place, then the tag 8 body at rest |

[design] The player's game tells each shove it takes once, whatever caused it.
Skip a zero or non-finite shove. Limit each axis to 4096 units/s and reject
larger values on receipt. A shove can precede the lying state or the local
body by up to one second. Launch the whole body from the pose on this screen,
even if it has just started falling. Push an already fallen body at its pelvis.
Only the ordinary lying flag starts and ends the fall. Death wins over it.
With a lost packet or no agreement, the ordinary fall still works.

[design] While lying still, tell the resting pose again for late arrivals.
Move a copy as one piece only if it lay before it was drawn here or out of
sight for half a second of consecutive eligible checks, within 4096 units
of its player's feet. Wait for loaded collision and rebuild awake to settle
on local ground. A resting pose never launches a body. Discard pending
work on departure, loading, loss or a change of place. Retire the live
body and its cached pose before a reference passes to another occupant.
Start the get-up over the local body and close the gap to the player's feet
and heading during the rising part of the clip.

## Not covered

An NPC that fights a guest away from the host (`far_combat.rs`) is not drawn on
the host, so there is no clip to tell and its copy plays its own; and the timing within an
automatic weapon's burst. A knocked-down body's limbs lie as they fell in each game until it is
at rest and out of sight, and one that lies on its other side on a guest stays on it while it
is seen.
