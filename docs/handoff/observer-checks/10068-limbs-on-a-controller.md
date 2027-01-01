# How does the controller choose a limb on STATS, and what do the sticks do on the maps?

Priority: P2

Needs: a save with two limbs hurt, a few Stimpaks and Doctor's Bags; a controller; a short video.

Spec: #10068, docs/spec-notes/pipboy.md §5.1 ("The controller's limb mode").

X goes into the limbs, the left stick moves the choice, the chosen part and its bar fade out and
in, and B goes back [observed: #10068]. The rest of NVForever's mode is a guess [hypothesis].

Steps, in the original, on STATS > CND with a controller:

1. Press X. Which part is chosen first: always the head, the worst hurt, or the last one?
2. From each of the six parts push the left stick up, down, left and right, and write down where
   the choice goes. NVForever, by where the parts stand on the screen:

   | From | Up | Down | Left | Right |
   | --- | --- | --- | --- | --- |
   | head | stays | torso | arm at the left | arm at the right |
   | torso | head | leg at the right | arm at the left | arm at the right |
   | arm at the left | head | leg under it | stays | torso |
   | arm at the right | head | leg under it | torso | stays |
   | leg at the left | arm above it | stays | stays | other leg |
   | leg at the right | arm above it | stays | other leg | stays |

3. Does the D-pad do the same? Do LT, RT, X and Start do anything in the mode?
4. Press A on a hurt part, then on a whole one: what is used, and does the mode go on? The same
   with Y, in Hardcore and outside it.
5. How long does one fade out and in take, and does the part go out altogether?
6. With the mouse: does pointing at a part or its bar draw a box, and where does it stand?
   (NVForever's box follows the bar's picture, which the reporter saw stand off the limb.)

The maps, on DATA with a controller (the report gives them from memory):

7. Local and World Map: what does each stick do (move the map, zoom, move a pointer), and the
   triggers and the D-pad? NVForever's: docs/design/controller.md §3.
