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
- An NPC near a guest and not drawn on the host is told as walking (its limp is told, below).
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
- [design] The host tells it by the game's rule (`limping::limps`: alive, a crippled leg, no
  Ignore Crippled Limbs) and not by what its drawn copy plays, so an NPC near a guest and not
  drawn on the host limps there too, and the limp does not change as the host starts or stops
  drawing it. The legs are read five times a second.
- A copy is not slowed by its leg here: it moves as fast as its pose does. The host slows the
  NPC itself, drawn or not [design].

## A killed NPC (#6406)

| Tag | Act | What it says |
|---|---|---|
| 6 | dies | A blow killed it: its hit location, and the shove its body took (point and change of velocity, whole game units) |
| 9 | dies with a blast shove | The same fields as tag 6 when the shove includes a guest's blast |

- That it is dead goes on the reliable stream as before. This says of what: the copy's death is
  given the blow's hit location, and its body the shove once it falls as a ragdoll, waiting up
  to two seconds for it. The shoves of one frame (a shotgun's pellets) go as one, at
  the middle of where they struck. The kill is told once more 0.15 s later, for a burst of
  loss, and a body the guest's own shot shoved as it lay is not shoved for it again.
- The two games' ragdolls still fall by their own physics from slightly different poses, so
  the body lands about the same way and not in the same spot; where it comes to rest is told
  as before (`corpses_out`).
- A guest's blast can push a dying NPC on the host. Its death report uses tag 9
  so older guests skip a shove their own blast may already have applied. Both
  tags use the same death count. If several pushes combine in that frame,
  the whole report uses tag 9. The reliable death and resting pose still reach
  older guests. A death with neither a shove nor a hit location needs no act.
- A guest moves a body that died in sight to the host's place only while nobody there sees it
  (`replication::corpses_in`): where it lies and where it goes both out of every camera's view
  for half a second, and the body not being looted. One the guest carried stays where it was
  put down until the host's body moves: the host is not told of a carried body, so each game
  has it in its own place then. A piece shot off on the guest stays where it lies, and a body
  in other pieces than the host's stays as it fell. A piece that has not come to rest on the
  guest goes where the host's lies: one lost while the body was not drawn there (below), or one
  of a body that left the guest's world in a fall. So does any piece when the host's trunk lies
  more than 256 units from the guest's: the host has moved the body since (#10950). One drawn
  dead, or drawn alive for less than a second, can take the host's pose as soon as nobody is looting it.
- [design] The host's rest already includes the fall and its blow. The guest puts it back
  asleep without lifting or dropping it to fit local ground. A later hit, grab or scripted
  move can move it again. A new destination starts its own half second out of view.
- A death with no blow on the body (a script's, a poison's) is told nothing more of. Nor is one
  by a blast of the host's own: it strikes no one part of the body, and this engine does not
  throw somebody it kills, in single player either, so the body drops where it stood in both
  games. Only a guest's blast throws somebody it kills on the host. An NPC that a blast knocks
  down and does not kill is #9904.

- [design] A part that comes off is told once, as it happens (`Effect::Dismember`), with its
  gore. For a guest that joins, comes back or walks up later the parts an actor has lost are
  also part of its state (`Value::Gone`, #11126), told once they have been gone for a second and
  before the pose the body lies in. That guest takes them off without the gore. They are told
  again after each change of `Value::Life`: the guest makes a revived actor whole, the host may
  not (ResurrectActor 1). The two can come in either order, so the guest keeps the host's word
  for the actor's present life and takes the parts off again after its own revive. The state goes
  only where both sides have the optional feature 11126 (`features/parts-gone.wire`); an older
  guest still sees such a body whole.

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
- Somebody killed by a blast of the host's own is not thrown, so there is none to tell. A
  guest's lethal blast uses the death report above. Tag 7 is for knockdowns.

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
  has it too. The final sample uses the sides the host chose at the rise. A change of
  KNOCKED goes out on that replication tick even for distant actors. Within a stream, only rest
  samples refresh on a repeated count. The dead are told by their whole pose (`replication::corpses_out`).
- **Steered.** A guest pulls its own falling ragdoll there ([ragdoll](../spec-notes/ragdoll.md),
  "Steering"), from the moment it has its throw, or 0.1 s into a fall without one. What is told
  is a little old, so it is compared with where the guest's own body was 0.1 s ago, and that gap
  is added to where the body is now. Two equal falls have no gap.
  [design] If the first comparison puts either trunk bone more than 0.6 rad from its
  target, use the newest reported rotations directly for this throw. Adding the old
  angular gap again can repeat up to 0.8 rad of a turn already made at the steering
  limit. Position and velocity still use the same comparison. When both bones have
  a large turn to make, the limbs share the acceleration in free flight. A new push
  starts the comparison over. Told nothing for 0.2 s, it
  falls on by itself. A rest sample lasts up to 4 s. Samples arriving together are spaced
  back in time so the newest is at most 0.1 s ahead. Another shove cancels the old rest
  target and local comparison history, keeping new movement already heard. If the push
  arrives after the new rest, the guest ignores repeats for 0.2 s, then waits for two
  reports of that count at least 0.2 s apart. This keeps one late copy of the retired
  count from restoring the previous target.
  A repeat push also ends the exemption for a body the guest carried and released.
- **Lying in sight it is left as it lies.** Out of every camera's view for half a second, and
  not looked through, a body more than 10 units or 15° from the host's is moved there as one
  piece. One that lay before the guest came can be moved at once. [design] Once placed,
  that drawn body waits out of view for later moves even across a stream restart. A whole pose takes
  precedence and has no distance threshold. Both placements wait while the body is looted.
  A whole pose may precede the first knockdown by up to a second. A rise clears pending
  poses. For an NPC tracked with this tag, a later pose can also wait up to a second
  for the knockdown. After a rise or repeat push, that copy checks an ambiguous whole
  pose against the new resting pelvis within the same 10 units and 15°. If the track
  disappears or the actor dies while the pose waits for that check, the guest drops it.
  A death has its own whole pose.
- **Getting up** [design] the guest compares its last drawn fall with the latest fresh lie
  when the host clears KNOCKED. If either the pelvis or chest still differs by more than
  0.6 rad in 3D, use the sides measured on the local bones. This avoids rolling the body
  into the opposite clip after a wall or the ground stopped its turn. For a close call
  or without a local trunk sample, the host decides. Each fills in sides the other
  cannot tell. A later packet cannot change the clip.
  Depending on the skeleton, the game chooses a clip by the face or the side that points up.
  The clip starts over the local body. If the host's choice changes the clip and the clip
  drives the pelvis, the pelvis turns from its last drawn orientation into the clip over at
  most 0.3 s. The move to the host takes the last 60 % of the clip, when the actor rises.
  The turn continues in the same direction across a half turn.
  More than 256 units away horizontally or at least 48 units away vertically, it goes
  straight to the host's place once that part of the clip starts.
- [design] The guest logs the larger 3D trunk error at the start of steering and at
  get-up. The get-up line also gives the horizontal distance, the signed pelvis heading
  difference and the face chosen and last reported. The clip alignment log measures a
  separate turn from the clip's pelvis-to-head line to the local ragdoll's.
- **A peer without the tag** skips it. One without the lane is sent no acts. The falling copy
  gets no steering from this tag. Whole resting poses still travel on the reliable stream.

## A weapon out of the hand (#11002)

| Tag | Act | What it says |
|---|---|---|
| 10 | disarmed | The weapon that fell out of the living NPC's hand |

- The weapon on the ground is the host's and goes as any shared drop does. This act takes the
  one in the hand off the copy: one unit leaves the copy's inventory, with nothing placed, and
  the hand lets go. A spare stays, and what the NPC draws next is its pose's to say.
- Told once more 0.15 s later, as a kill is; a guest takes one of the two. Lost both times, or
  by a guest not near the NPC, the copy keeps the weapon until its pose names another.
- Not told for the dead, whose hands each game empties itself.

## Not covered

An NPC that fights a guest away from the host (`far_combat.rs`) is not drawn on
the host, so there is no clip to tell and its copy plays its own; and the timing within an
automatic weapon's burst. A knocked-down body's limbs lie as they fell in each game until it is
at rest and out of sight or begins to get up.
