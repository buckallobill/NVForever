# On the level-up menu's skills page, does a held D-pad or stick direction repeat?

Priority: P3
Needs: a person with an Xbox controller, the controller as the only device; any save a
level short of the next one (or a console `advlevel` where that is allowed); video of the
menu
Spec: #9088, [levelup.md](../../spec-notes/levelup.md) §2 and §5,
[controller.md](../../design/controller.md)

Ours since #9088: holding the D-pad's or the left stick's Right or Left on the skills page
raises or lowers the chosen skill again after 0.4 s and then every 0.1 s, as a held arrow
key does (`nvf_play::key_repeat`; those timings are ours, not measured). Before #9088 a
held push gave one point and the player had to push once for each of the level's points.
The Vigor Tester and the SPECIAL page (1048) still give one point a push (#3640), and the
level-up menu's perks page takes nothing sideways.

That the original repeats a held controller direction here is a [hypothesis]: the skill
rows carry `repeathorizontal` [documented: `levelup_menu.xml`] and the keyboard's Left and
Right repeat on them, but no capture of a held D-pad or stick on this page exists. The
player's report is evidence only that NVForever did not repeat.

In the original, with the controller as the only device, open the level-up menu with
several points to spend and report, each on its own:

- With the D-pad's Right held down on a skill row: does the value keep rising, or does it
  rise once? If it keeps rising, how long before the second point (count the frames from
  the video), and how many points a second after that — does the rate speed up the longer
  it is held, or stay level?
- The same for the D-pad's Left (lowering back towards the starting value), and for the
  left stick pushed right and left and held.
- Does a held push stop at the last point, at 100 in the row, or at the row's starting
  value when lowering — and does the menu make its refusal sound each frame it is stuck, or
  once?
- On the perks page at a perk level: does the D-pad or stick sideways do anything at all?
- The keyboard for comparison: holding Right on a skill row, does it repeat at the same
  rate as the controller's?
