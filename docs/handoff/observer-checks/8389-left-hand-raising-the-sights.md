# Does the left hand leave the rifle while it is raised to the sights?

Priority: P3
Needs: the original without animation mods, a person at the keyboard, video at 60 frames a
second or more; a Varmint Rifle, then a Hunting Shotgun and a 10mm Pistol
Spec: #8389, [player-body.md](../../design/player-body.md) (the left hand while the aim
clips cross over)

Going down the sights crosses the hold (`2hraim.kf`) over to the sights clip
(`2hraimis.kf`). Blended bone by bone, as NVForever did, the left hand comes off the gun half
way and closes on it again: 0.9 units past its final place, sideways [observed: measured on
the two clips, #8389; a player's clip of NVForever]. Whether the original shows the same is
not known [hypothesis: it blends the same clips, so it may]. Since #8389 NVForever takes the
hand straight along the gun from one clip's place to the other's, the left arm solved to it
[design], in first person, for a hand that holds the gun in both clips.

1. In first person, standing still in good light with the Varmint Rifle out, hold and let go
   of aim five times. Film it, and step through the frames of the way up and the way down.
2. Report, for the way up and down: do the left hand's fingers leave the barrel or the
   fore-end, about how far (against the barrel's thickness) and in which part of the way? How
   long does the way take?
3. The same with the shotgun, and with the pistol (does its left hand come to the grip from
   the side, and along what path?).

If the original's hand stays on the gun, the rule stands and its tag becomes [observed]. If it
leaves the gun as the plain blend does, that is the owner's choice: keep the straight way or
go back to the blend.
