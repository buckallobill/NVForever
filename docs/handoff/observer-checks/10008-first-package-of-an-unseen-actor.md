# Is an actor nobody has seen yet at its first package's place, or on its way there?

Priority: P2
Needs: a new game or a save from before the town was visited, unattended; Tale of Two
Wastelands for Shorty, any town of the Mojave otherwise
Spec: #10008, [packages.md](../../spec-notes/packages.md) §8.1

Ours [hypothesis]: at its first update out of the loaded area it is put at its package's
place, without walking, when neither end of the walk is in the loaded area.

1. TTW, before MS01: stand outdoors in Big Town without having been in its houses. Every few
   seconds write down the cell, position and current package of ShortyREF (0x06028029) and
   RedRef (0x06025252), for 10 minutes.
2. The same for an actor of the Mojave placed in one interior whose first package is in
   another one, the player walking up to the town.

Report whether the actor is ever outdoors, and when its cell changes.
