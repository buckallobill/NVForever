# Does the original name a moveable static with a display name under the crosshair?

Priority: P3
Needs: the observer with screenshots; a save with the Wild Wasteland trait (or
`WildWastelandEnabler.enable` in the console) for the skeletons; any save for the rest
Spec: #7011, [reticle.md](../../spec-notes/reticle.md) §9

Ours [hypothesis: the player's report R-XMG6RJ8K]: a moveable static (MSTT) with a FULL
shows that name alone under the crosshair, no action, and E does nothing; only where its
collision is hit, never through its render box alone. One without a FULL shows nothing.

In the original: take a screenshot of the crosshair on Owen (0x00161989) and on Beru
(0x00161988) outside Nipton, then press E on each and say what happens. Do the same on a
Stool (MSTT 0x000A48BA) in Gomorrah (cell Gomorrah01) and on a dining chair
(SubDiningChair 0x0008F8B5) in REPCONN's basement (RocketLabBasement), and look through
the dust cloud RepConFXDustMyst in RocketLabTop: say whether its name ever
shows. Last, aim at a placed moveable static whose base has no FULL and say whether
anything shows.
