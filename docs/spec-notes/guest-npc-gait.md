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

[design] Keep the sample before the draw time too, while estimating the rate
from the newest eight as before. Bound the history even for a burst of packets. Poses heard
together are spaced back from the time they were heard, never into the future, so a stop
after a stall is drawn on time and a pause still counts as one [design].
[hypothesis] This can explain a short slide on approach in #9588. The later
reports have no frame trace to establish which transition the guests saw.

[design] Two more ways to a body that moves on a standing clip are closed. Only the host sets a
followed NPC's stance: the guest's own packages no longer crouch it, which could pick a set
without a walk. A step that counted as walking keeps a gait when the NPC's size or pace puts it
under the standing speed in the clip's own units.

The host sends the stance of an NPC it does not draw from its own sneak rule, so the guest's
copy stays crouched when the host walks away [design].

A push moves an NPC whose poses both say it stands. The speed floor does not start a walk for
it. A walk already playing keeps the floor until its last interval is drawn [design].
