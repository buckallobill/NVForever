# How far do the triggers and bumpers move "How many?" when the share is not a whole number?

Priority: P3

Needs: a save with stacks of 7, 18 and 40 alike units and a container near by; a person
with a controller; a short video of the box.

Spec: #10070, docs/spec-notes/barter-menu.md §7.

The triggers move the amount by 25 % and the bumpers by 10 % of the most that can be
chosen, right up and left down [observed: #10070]. NVForever rounds the share to the
nearest unit, moves by at least one, and moves once however long the button is held
[hypothesis].

Steps, in the original:

1. Store the stack of 40 in the container, so the box opens at 40. Press LT once, then LB
   once, and write down the amount after each (NVForever: 30, 26).
2. The same with 18 (NVForever: 13, 11) and with 7 (NVForever: 5, 4).
3. With 40, hold LT for two seconds: does the amount go on falling, and how fast?
4. With 40, press RT at 35: does it stop at 40?
5. At the campfire, with the ingredients for several of one recipe: is the box the same?

Report the amounts, and which of rounding down, up or to the nearest fits them.
