# Where does a corpse lie after a script moves it?

Priority: P2
Needs: a save on open ground (nvfairport), unattended, screenshots.
Spec: #6119; docs/spec-notes/ragdoll.md §4.

NVForever takes the body to the place given, in the pose it lies in, and lets it fall to
rest there [design]. Nothing documented says what the original does once the ragdoll has
started.

1. Place a gecko 600 units in front of the player, kill it (`killactor`) and wait 5 s.
   Take a screenshot and note GetPos X, Y, Z.
2. `moveto player 0 200 20` on it. Take a screenshot at once and 3 s later, with GetPos X, Y,
   Z and `player.GetLineOfSight` on it each time.
3. The same with a person.
4. The same with SetPos Z, 200 units up, in place of MoveTo.

Report where the body is drawn after each step (at the old place, at the new one, or not at
all), whether it falls again or keeps its pose, and the positions and readings.
