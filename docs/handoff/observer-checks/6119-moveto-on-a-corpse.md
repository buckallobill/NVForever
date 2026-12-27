# Does a corpse hang in the air after SetPos?

Priority: P3
Needs: a save on open ground (nvfairport), unattended, screenshots.
Spec: #6119; docs/spec-notes/ragdoll.md §4.

MoveTo is answered (2026-12-26, job p62a_moveto_corpse_6119): the body goes along, settles
within half a second and lies there. After `SetPos Z`, 200 units up, GetPos stays 200 higher
for 6 s [observed: the same job], but no picture shows an ordinary corpse there: in that job
it lay out of view, and in p62c_setpos_corpse_6119 the bodies had been killed with
SetActorsAI 0 and had never fallen over.

Run p62d_setpos_corpse_6119 (tools/capture/jobs/make_observer_o57_jobs.py; written, not run):
the body is held by SetRestrained until the kill, falls in view, then is raised. Report where
it is drawn 1, 10, 30, 90, 210 and 510 frames later, and after a PushActorAway.
