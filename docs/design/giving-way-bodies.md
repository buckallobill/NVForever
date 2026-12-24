# Bodies that give way: animation held with limited strength

[design, 2026-12-23] A proposal, nothing built. It follows the experimental ragdolls
(docs/spec-notes/ragdoll.md §9) and is started once those are filmed and look right. The
animations procedural today stay until a film shows this way is better, one at a time.

## What it is for

A body that follows an animated pose with only so much strength, and gives way when it is
hit, pulled or shaken: from fully animated to fully limp, for each part of the body. The
engine's function knows nothing of what pulls: a mod or the engine sets strengths, forces
come from physics.

## What there is already

- The physics library's joint motors turn a joint towards an angle with a stiffness, a
  damping and a most torque. That cap is the giving way: a harder pull wins.
- `physical-rig` (docs/design/code-mods-0.4-animation.md §6.5, §16) builds a living actor's
  ragdoll with every body **kinematic**, **powered** (motors) or **limp**, writes the bodies
  back to the bones, eases a body back over 0.2 s, and stands the actor up again.
- Soft stops, the weak pull and the scatter work on a rig's limp bodies already.

## What is missing

1. **The engine as the source of the target.** Today a mod must sample the pose and send a
   target for every body each frame. The engine has that pose: in `pose_rigs`, after foot
   placement, head turning and the mods' own poses, and before the bodies are written over
   it, each bone still holds what the animation wants. Read there, kept for the next step (a
   frame late, as kinematic bodies are now).
2. **One number for each part.** `strength` 0 to 1: 1 is kinematic (no cost in accuracy,
   today's path), 0 is limp, between them a motor whose most torque is that share of what
   holds the limb out level against its own weight, times a fixed margin. Tied to the
   weight, one number suits a wrist, a thigh, a super mutant and a gecko.
3. **The trunk.** Limbs hang from a kinematic trunk and need nothing more. A trunk that
   gives way needs a push that holds it over its feet: a capped force and turn towards the
   animated place, only while a foot has ground under it, so nobody is held up in the air.
   Pulled further than a set distance from that place, it lets go and the actor falls: that
   is the stumble before going down. It is the hardest part and comes last.
4. **Coming back.** Strength rises over a given time, not at once. After a fall the actor
   gets up as after a knock-down today.

## Order of building, each filmed before the next

1. Arms, head and spine give way, the pelvis kinematic: a rider or a walker jolted.
2. Legs give way, the pelvis kinematic: feet drag, foot placement fades by the leg's
   strength so the two never pull at one foot.
3. The pelvis: tug, stumble, fall.

## Interface

One function beside `set-modes`, with the permission it has (`physics.rig`): the strengths
of named bodies and the time to reach them. A body with a strength takes its target from the
animation; `set-targets` still overrides it. This needs a change of the 0.4 WIT and so one
rebuild of the Luau host, done once, with the first step. The setting Experimental ragdolls
does not switch this on: nothing in the game asks for it by itself.

## Cost

A person's rig is 18 bodies and 17 joints in the physics step for as long as it is held, on
top of the character. It is built only while a strength is below 1 and dropped once every
part is back. The present limit of 24 rigs a mod stands. To be measured, in a release build,
with 1, 8 and 24 rigs before the first step is called done. [open]

## Co-op

Strengths are set in every player's game, as `set_limp_feel` is. Limbs may differ a little
between the screens; the kinematic pelvis keeps the place the same. Once the pelvis gives way
the host's place counts: friends' games need the host's pelvis while it does, which today is
sent for no rig (§26 of the animation document is not in this build). That is work of its own
before the third step works in co-op. [open]

## Risks

- Motors and foot placement at one foot: solved by fading, step 2.
- Shaking at high strength on light bodies (hands, neck): those stay kinematic until their
  parent gives way.
- An actor in dialogue, on furniture or in an idle: arms may give way; the pelvis follows the
  rules the rig has now (§16, "Over the engine's own animation").
