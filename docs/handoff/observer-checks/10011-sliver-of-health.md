# Does an actor with less than one point of health left live?

Priority: P3
Needs: the console; any save with a living NPC or creature near, unattended possible
Spec: #10011, [vats-classic.md](../../design/vats-classic.md) §8.1

In NVForever an actor dies when its health reaches 0; with 0.1 left it lives and the next
hit kills it [hypothesis]. A player's V.A.T.S. queue took a target from 100 to 0.1 with one
shot, went on, and the next shot killed it and took off an arm.

Select a living actor that is not essential, read `getav health` as h, then
`damageav health` by h - 0.1. Report `getdead` and `getav health`; the same leaving 0.5 and
0.9. Then, for one that lives, whether V.A.T.S. shows its health as empty.
