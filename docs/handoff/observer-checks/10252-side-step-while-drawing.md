# Which way does a gunman's body turn when he side-steps left while drawing?

Priority: P3
Needs: the save `nvftest`, unattended, screenshots
Spec: #10252; docs/design/combat-ai.md §23

**NVForever now.** Until the draw ends the legs play the unarmed moves; the unarmed step to
the left turns the whole body 76° from the way the actor faces [observed: kf_pose_compare,
combat-ai.md §23]. The first shot waits until the weapon's own step has faded in [design].

**In the original.** A person with a two-handed gun, holstered, side-stepping left past a
standing player as a fight begins (StartCombat on them at about 200 units; repeat until one
steps left while drawing). Sample every frame from the draw to one second after the first
shot: GetAnimAction, IsWeaponOut, the actor's angle Z, the bearing to the player, and the
places of the pelvis, the right hand and the weapon's muzzle.

**Report.** How far the pelvis and the weapon point off the bearing during the draw and at the
first shot; how long after the end of the draw that shot comes; screenshots of the draw.
