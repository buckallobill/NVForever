# With SayTo, does the target look at the speaker, and does noTargetLookFlag 1 stop it?

Priority: P3
Needs: the nvftest save (Ringo at the GSGasStation, as check 218 used it) or any save with a
standing named actor near the player and a second actor beside him; a person at the
keyboard; the console; screenshots or video of the target's head.
Spec: #7902 (register rule `say-to-no-target-look`, [contested-rules.md](../contested-rules.md));
[dialogue-play.md](../../design/dialogue-play.md) §9.2; check 218 in
[observer-checks.md](../observer-checks.md); #2796.

What NVForever does (`crates/fnv-game/src/functions/misc.rs` `say_to`, `Game::facings`):
the speaker turns its head and body to the target with the flag as without it [observed:
check 218, o31_218_sayto_flag, o31_218b_sayto_flag]. The target looks at the speaker (head
only) without the flag, and is not made to look with flag 1 [documented: GECK wiki SayTo,
"Joe is not forced to look at the speaker"; the head only is design]. Check 218 watched the
speaker only; what the original's target does has not been captured.

Steps, in the original:

1. Stand a second actor (the target) beside Ringo, both standing, the target facing away
   from Ringo (`GetHeadingAngle` on the target toward Ringo about 180).
2. `RingoRef.SayTo <target ref> GREETING 0 0`: does the target turn its head, or head and
   body, toward Ringo while the line is said, and how long after it starts? Repeat 3 times.
3. The same with `… GREETING 0 1`. Repeat 3 times.
4. If the McCarran tower is reachable in a save at VMS08: does Curtis turn while
   VMS08CurtisRadio1 is said (his package and idle at the walkway, the flag passed)?

Report, per run: the flag, whether the target's head and body turned (screenshots before
and during the line), the target's GetHeadingAngle toward the speaker before and 1 s in.

## Partial answer, 2026-12-15 (open: the target's head)

[observed: capture jobs `o45c_sayto_listener_7902`, `o45j_sayto_listener_7902` and
`o45t_sayto_heads_7902` (batch o45, #8270), save `nvftest`, `coc GSGasStation`. Easy Pete
was MoveTo'd 110 units in front of Ringo, both set to heading 0 (Pete facing away), then
`RingoRef.SayTo PeteRef GREETING 0 <flag>`. Pete's `GetHeadingAngle` to Ringo and his
position were read at 6-30 frame steps over the line (`IsTalking` on Ringo 1). There
were 3 runs per flag per job, 18 in all.]

- Pete's **body** turning does not tell the two flags apart. In the last two jobs (12 runs,
  each started only once Ringo was quiet), it turned 60° to 100° toward Ringo while the
  line was said in 2 of 6 flag-0 runs and 3 of 6 flag-1 runs. In the other runs it did
  not turn at all, or walked off on its own package (`GetCurrentAIProcedure` 0, moving
  10-90 units). In the first job's flag-1 runs Pete did not turn toward Ringo either.
  Pete's own sandboxing turns him as well, so these turns cannot be put down to SayTo
  [observed]. The speaker (Ringo, already facing Pete) stayed within 5° of him in every run.
- The target's **head** was not seen: the frames were from behind Pete or too dark to read
  his face. Still open: a person at the keyboard, or a lit spot with a target that has no
  sandbox package (a `PlaceAtMe` actor given `SetRestrained 1`, if that keeps its head
  free).
