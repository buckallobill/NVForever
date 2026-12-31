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
  than a second, can take the host's pose as soon as nobody is looting it.
- [design] The host's rest already includes the fall and its blow. The guest puts it back
  asleep without lifting or dropping it to fit local ground. A later hit, grab or scripted
  move can move it again. A new destination starts its own half second out of view.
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
  the tag), the copy falls where it stands and gets up at the host's place, as before. Where it
  comes to rest is always the host's; the two falls may differ a little.
- This engine gives no throw to somebody a blast kills, in single player or in co-op, so there
  is none to tell.

## Not covered

An NPC that fights a guest away from the host (`far_combat.rs`) is not drawn on
the host, so there is no clip to tell and its copy plays its own; and the timing within an
automatic weapon's burst.
