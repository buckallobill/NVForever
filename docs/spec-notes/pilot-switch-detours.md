# Quest Pilot switch detours

- [observed in NVForever] The reported Lonesome Road runs repeatedly
  walked toward the blast-door control from the locked door on its own
  approach. Each child walk started with empty attempt history. The
  nested walks accumulated until the stall watchdog stopped the step.
  [Issue #5268](https://github.com/LootJunkieAzza/NVForever/issues/5268)
- [design] Exclude the current walk target from switch candidates.
  Exclude an enclosing walk's target when reaching it would require
  another detour. Consider the remaining switches and terminal fallback.
- [design] A switch detour inherits the parent walk's attempted
  switch/door pairs. A distinct reachable switch can still be used,
  after which the parent walk replans toward its original goal.
- [design] Searching for a switch that enables an alternate disabled door
  uses the same target and ancestry checks as a locked-door detour.
  Its child walk inherits the same attempt history. An alternate door's
  switch is still tried once before waiting for the door to appear.
