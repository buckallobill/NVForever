# Does an explosion a script places take the rotation of the reference it is placed at?

Priority: P3
Needs: any save outdoors on level ground, a person at the keyboard (console), screenshots;
the second part needs Tale of Two Wastelands and a save before Megaton's bomb is set off
Spec: #10059, docs/spec-notes/explosion-effects.md §10

NVForever turns the model as the reference is turned [hypothesis]; an EXPL flagged "Always
Uses World Orientation" stands upright with no turn.

1. Pick an explosion without that flag whose model is not the same from every side. Place a
   small object on level ground, select it, `setangle z 0`, `placeatme <EXPL>`, and take a
   screenshot of the blast from a fixed spot.
2. The same with `setangle z 90`, then with `setangle x 45`. Report whether the blast turns
   and tilts with the object.
3. On a slope, with the object's angles all 0: does the blast stand upright or follow the
   slope?
4. With Tale of Two Wastelands: set off Megaton's bomb from Tenpenny Tower's balcony and take
   screenshots 3, 9, 15, 30 and 45 s after the flash, with the resolution and field of view.
   Report how high the cloud is in pixels.

**Step 4 is answered** [observed: p83a_megaton_from_the_balcony_10059]: the cloud's sizes are in
explosion-effects.md §10. The explosion was placed by script at its marker, not by the quest.
Steps 1 to 3 are open.
