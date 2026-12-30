# Survey View

Run the experimental game with `--codemod <path-to-survey-view>`. The example
requests a secondary camera and draws its feed in the upper left. A white dot marks
the local player, gold marks the remote host, and cyan marks other remote players.
The display rectangle is tuned for a 16:10 window. For a square panel, set
`rect.h = rect.w * windowWidth / windowHeight`.

The two tables at the top of main.luau set the extent, altitude above the player's
feet and depth below them. Width and height determine zoom. Lowering the camera
alone changes where clipping starts. A lower ceiling can still occlude a room.
Set the altitude below it and keep the floor within the depth interval.

This is a standalone example for API 0.3.1. It has no dependency on an existing
HUD, on another map mod, or on a game plugin. It uses events for ticks, game.read
for the player, render.rtt for the image, ui.overlay for markers and net.sync for
remote positions. The existing weather.get_state read requires weather.write.
The example reads only the interior flag and never sets weather or sends messages.

An empty pose list is normal when alone or in separate locations. In a shared game,
use the same engine build and example version on both PCs. The remote peer number
is session-local. Only the host can see a guest's stand-in in `actor_ref`.
Markers use the pose even when that reference is missing. The local player
uses `0x14` and never appears in the remote list.
