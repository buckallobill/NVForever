# Does a Use Weapon package that is to kill an actor fire on once its volleys are spent?

Priority: P2 (scripted kills of the main game and the add-ons wait on it)
Needs: Honest Hearts, a save at the start of its opening walk; unattended runs can do it with the console
Spec: #10965, docs/spec-notes/use-weapon.md §5, docs/design/use-weapon.md §3

NVForever now: a list package with Always Hit and damage, aimed at an actor who still lives
when its Number of Bursts are spent, fires the same volleys again at the next periodic choice
(about 20 s), without running its begin or end script again [hypothesis: the player report of
#10965, whose White Leg stood there after one volley and never killed Jed].

1. Play the opening up to the ambush. Before the White Leg `NVDLC02WhiteLegsTribalMQ01HREF`
   (HonestHearts.esm 0x01010148) appears, make Jed a ghost:
   `NVDLC02JedREF.setghost 1` (0x01009E7C).
2. Watch the White Leg for two minutes: how many shots he fires, and how long after the first
   volley the next begins, if one does.
3. `NVDLC02JedREF.setghost 0`, and watch two minutes more: whether Jed is shot.

Report the times of the shots, and whether the package changed (GetCurrentAIPackage).
