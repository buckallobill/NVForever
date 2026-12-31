# Guest NPC gait

[observed] In a 0.10.1 guest session on 2026-12-21, a person left furniture
and played armed Idle, moved at 76 units/s two frames later on Idle, then
played Forward about 0.17 s later. The same reference later logged 61 on Idle.

[documented] `coop.rs` (`NpcTrack::pose`) interpolates feet even on the
interval ending in a stop. `residents.rs` (`catch_up`) can also advance the
drawn feet after that stop. `locomotion.rs` (`Locomotion::step`) normally
lets a person's change of stance finish fading before starting a walk.

[hypothesis] A stance fade explains the short slide. A guest should animate
the horizontal distance actually drawn even when the host has already stopped.
Use 15 units/s as a buffer above 5–10 units/s corrections and below 30 units/s
walking. Keep placement jumps and furniture separate. Let a followed NPC
start a gait during a stance fade. Script animation reports follow playback.

[observed] Two-player runs in the Atomic Wrangler on 2026-12-21, one guard
watched from the guest: before the change it was moved during a stance fade 55
times and had no walk each time; after the change it was moved then 24 times
and walked each time. This confirms the stance fade as one cause.

[observed: coop.rs, NpcTrack::heard and pose, coop/replication.rs, sent_again]
Eight poses at 20 Hz span 0.35 s. After distant poses or standing still the
guest can still be drawing up to 0.6 s behind. Dropping the older poses then
advances the body only when a packet arrives. A one-frame step starts a gait
at zero weight and the next still frame can reverse it before it shows.

[design] Keep the sample before the draw time, up to 19 poses (0.65 s at
the usual spacing of 0.0375 s plus two ends). Estimate the rate from
the newest eight. End a batch at receipt so a stop cannot be dated far
in the future. For a walker already in motion, spread a batch over the time
since the last receipt, unless that was a gap longer than `NPC_GAP`.
Drawing closes the batch even if the clock stops. Use
37.5 ms spacing when there is no earlier pose. If the first pose after
a pause is a same-space placement of more than 64 units, keep it more
than `NPC_GAP` past the previous receipt. A smaller move keeps the
usual batch spacing.

[design] One pose can come late and the next a frame later. Stamped at
receipt, they made the NPC cover a whole 50 ms step in that frame. If
the guest has not reached the poses before the new ones, move the poses
after the step being drawn back towards it, 37.5 ms apart. That step
itself stays as it is. If the room is still too short, stamp the newest
pose after its receipt, by at most one host round (50 ms), and share what
there is evenly. Poses on time come 50 ms apart, so this extra delay goes
away again and a stop shows at most 50 ms later.

[hypothesis: calculation, not a game run] A steady walk or run at 20 Hz,
each pose up to 10, 30 or 60 ms late, drawn at 60 and 144 fps: the
fastest frame is 1.33 times the real speed. Stamped at receipt it was up
to 6 times.

[design] A short interval can fit two late poses on the drawing clock.
For prediction beyond the last pose use at least one host round (50 ms
at 20 Hz) for a step. Otherwise 3 units squeezed into 10 ms predict
300 units/s until the next pose, even on a steady 60 units/s walk.
Check the speed limit on that same prediction interval. For moves over
64 units, also reject jumps on the drawing clock. As before, skip
prediction when the two stamps are at most 1 ms apart.

[observed: coop.rs, NpcTrack::carried_on and pose] At 60 units/s, 0.1 s
behind, a guest projects the walker 12 units past its last pose after
0.3 s. Packing six 3-unit steps 37.5 ms apart puts that same frame
only 10 units on. Even a steady walk can then go backwards.

[hypothesis] This can explain a short slide on approach in #9588. The later
reports have no frame trace to establish which transition the guests saw.

[design] For an accepted horizontal step, use at least the standing
threshold in clip units if either end of the drawn interval reports
movement. This covers scale and pace, including the interval into a stop
and catch-up after the last pose. A frame can cross the stop and finish
between two copies of it. Keep the sample at or before the earlier end
of the frame, subject to the history cap. Look back over unchanged
horizontal positions within that frame to find the step into the stop.
A placement or a push between standing poses gets no boost, even during
a walk fade.

[observed: locomotion.rs, drive_one and attack_anims.rs, CombatPose::layers]
A creature's attack can use a head-only clip while moving. At four times
scale, a step of 18 units/s reads as 4.5, below the standing threshold of
5. [design] Count the followed gait for this choice too, so the attack
leaves the legs free. Keep the usual attack when the feet stop.
