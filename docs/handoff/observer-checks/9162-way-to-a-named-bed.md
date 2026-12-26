# Which way does a sleeper go to the bed its package names?

Priority: P2
Needs: the original game, no save (a cell loaded in the evening); unattended capture, a
position trace and a few screenshots; fnvtool for the marker positions.
Spec: #9162; docs/spec-notes/furniture.md §5 question 1 and §7 (The way to a bed).

**What NVForever does now** [design, #9162]. An actor whose Sleep package's location is
the bed itself with radius 0 walks over the navmesh to one of the bed's enabled, free
entry markers, the one with the shortest way to it, and gets in from there. When no
marker is within 64 units of a place it can walk to, it goes towards the bed's origin as
near as the navmesh lets it and takes the last steps in a straight line.

**Steps.** With `fnvtool`, find a Sleep package near a bed reference with radius 0 whose
bed has two enabled markers and a sleeper that starts in another room (in a Tale of Two
Wastelands load order, Andale's JackSmithREF on AndaleJackSmithSleep23x6 is one). Load the
cell shortly before the package's hour and log the sleeper's position, heading,
`GetSleeping` and `GetFurnitureMarkerID` every frame until it lies.

1. Where does it stop walking and start getting in: at a marker, and how far from it?
2. Is it the marker nearest to where it came from, nearest by the way it walks, or always
   the same one? Repeat from the other side of the bed (`MoveTo` before the hour).
3. Does it ever pass through the frame?
4. With a bed whose nearer marker is against a wall: does it go round to the open side?
