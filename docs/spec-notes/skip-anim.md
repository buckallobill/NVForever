# SkipAnim

`[documented: GECK wiki https://geckwiki.com/index.php?title=SkipAnim]` `SkipAnim` is a
no-argument reference command (`[actor.]SkipAnim`) that skips the calling reference's
current animation.

## Opcode status (`Part of #6253`)

`SkipAnim` is not called by the base New Vegas masters, and its native bytecode opcode
awaits a permitted original-game bytecode capture. Per `schemas/script/README.md`, its
catalogue row in `schemas/script/functions.json` omits `opcodes` and `opcode_evidence`,
and `fnv-game` dispatches source calls by name (`anims::handles_source` /
`anims::call_source`) and console lookup (`console::skip_anim`).

## Runtime behavior

`[design]` In `fnv-game`, `anims::skip_anim` clears any active object animation group
(`g.anims.set_playing(on, None)`), removes pending object animation group requests
(`g.anims.requests`), clears the calling reference's playing idle state
(`g.set_idle_playing(on, None)`), removes pending `idle_requests` and `idle_picks` for
that reference, and queues `g.gaps.idle_stops` so the live engine stops the idle on the
next frame. Non-idle skeletal animation skip is not separately queued.
