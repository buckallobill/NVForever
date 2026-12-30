# Code mod gameplay interfaces

[design] The host delivers each gameplay event to subscribers in mod load order,
once per mod even if several filters match. Each mod can register up to 256
distinct filters by event kind, optional subject reference and optional form.
A stage delivers at most 1,024 events: 1,020 gameplay events and box replies
combined, one each for game-loaded, new-game and before-save, and one optional
frame tick. Repeated pending notifications of the same lifecycle kind coalesce.
The host drains the reserved lifecycle slots first in arrival order, including
immediately before a save snapshot. Gameplay events and box replies follow in
their shared first-in, first-out order. The tick follows this drain, and events
from its callbacks can use the remaining gameplay budget. Excess ordinary
gameplay events are discarded at the stage boundary. An unanswered box
reserves one of the 1,020 slots until its reply is queued or the box is
discarded. Queued replies survive the stage boundary until delivered and go
only to the instance that opened the box.

[design] Each hook input starts with a version byte of 1, followed by a
little-endian IEEE-754 f64 chaining value and then the context fields listed
below. Each output is exactly 9 bytes, the version byte and a little-endian
f64. Context IDs and source codes occupy four little-endian bytes each.
An absent ID is encoded as zero. The buying flag is one byte, 0 or 1.

| Hook | Context fields in order | Input bytes | Accepted output |
| --- | --- | ---: | --- |
| Damage | Target, optional attacker, optional weapon | 21 | 0 through the largest finite f32 |
| Hit chance | Target, weapon | 17 | 0–100 percent |
| Barter price | Vendor, item, buying | 18 | 0 through u32::MAX caps |
| XP reward | Source | 13 | 0 through u32::MAX XP |
| Loot roll | Holder, list | 17 | Whole number 0–16 |
| Fall damage | Actor | 13 | 0 through the largest finite f32 |

[design] Hook registration is init-only. The next mod gets the preceding valid
result in load order. Invalid payloads pass the previous value through.
A trap or fuel exhaustion also passes through the previous value and stops the
faulting mod for the session. Game writes, script calls, storage writes and UI
mutations return typed wrong-stage errors inside a hook, including storage
removal. Native and WASI random imports trap with wrong-stage before reading
from the RNG or disclosing the WASI seed.
The same fuel and canonical transfer limits apply as for other gameplay calls.

[design] A permitted package may supply config.toml of up to 64 KiB with up to
128 setting tables. Each key is at most 64 bytes. The tables declare float,
int, bool or text defaults, optional numeric min and max, and an optional
description. Text and descriptions are at most 4,096 UTF-8 bytes each. The
player's codemods.ini is opened without following links from an anchored game
home directory and read up to 256 KiB. Type or range errors in a mod's
section use that key's default. Config reload reports effective changes in
mod load order and key order.

[design] UI tile paths are limited to 1,024 UTF-8 bytes and UI text to 4,096.
A message box accepts one to eight buttons of at most 256 bytes each. Up to
eight boxes or queued answers per mod may be pending, and box handles increase
within the attached game. Box state belongs to the current gameplay session.
Each package instance has a unique, increasing identity. A failed init removes
that instance's outstanding boxes and queued replies.
The host opens UI XML relative to the same verified package directory, reads
at most 32 XML files of 256 KiB each, and examines at most 512 directory
entries. Files are presented in filename order.

## Local co-op poses and secondary cameras

[design] A gameplay mod with `net.sync` can read remote feet and yaw from
the last local lobby update. Use the puppet's interpolation clock and game
axes. Omit self, lost or loading peers and peers outside the current place.
Only the host can report a guest's local stand-in ID, when available.
The first read with no active reader returns an empty list. Once that
callback commits, collect a shared snapshot on each connected update.
Clear the snapshot on disconnect and stop collecting when the last reader
retires. The pose read adds no packets or save data.

[design] With `render.rtt`, a mod can give its own camera a fixed full
width and height in game units. Width, height and far range from 1 to
1,000,000. Near ranges from 0 to far minus 1. Keep distance fog outside
this box. If a camera receives a lens command in its creation batch, apply
pose, lens and enable changes in call order before the first frame. Otherwise
keep the active first frame at the creation pose and FOV. Clearing the lens
restores the latest perspective FOV. Binding an orthographic camera with
negative HUD order puts its image behind ordinary Code Mod overlays.

[design] Orthographic post effects use parallel rays. Zero in
`mod_camera.forward.w` identifies these views. With a depth prepass, expose
linear reverse depth from 1 at the near plane to 0 at the far plane.
