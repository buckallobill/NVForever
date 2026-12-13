# Nipton: where Vulpes greets the player, and Recon the Nipton Town Hall

Issue #7010 (player report): Keep Your Eyes on the Prize's first objective ticks when Vulpes
Inculta greets the player, before the player has been to the town hall. This note says what
the data does. Every fact below is [documented: FalloutNV.esm, read with `fnvtool esm decode`,
`fnvtool script decompile`, `fnvtool dialogue lines --info` and `fnvtool ai show`] unless
tagged otherwise.

## 1. The objective

- Quest vMojaveGhost (QUST 0x00144124, "Keep Your Eyes on the Prize"). Stage 10's result
  script shows objective 10, "Recon the Nipton Town Hall for Ranger Ghost.", whose target is
  XMarker 0x00144B8A, placed at (-33142, -91434, 6804) in WastelandNV, in front of Nipton's
  town hall. Stage 20's result script completes objective 10 and shows objective 20, "Return
  to Ranger Ghost at Mojave Outpost."
- No trigger, quest script or distance check completes objective 10 by the player reaching
  that marker. The quest's own script (SCPT 0x00144123) has no blocks.
- What completes it:
  - Vulpes's greeting lines. The VNipton (0x00131E7C) GREETING lines spoken by
    VLegionaryVulpesInculta: INFO 0x0014F02C, 0x0014F02D, 0x0014F02E, 0x0013AC1A,
    0x0013AC1B, 0x00164AD4, 0x00164AD5, 0x00164AD6, 0x00164AD7 and 0x00164AD9. Each end
    script runs: if vMojaveGhost's stage is 10, `SetObjectiveCompleted vMojaveGhost 10 1`
    and `SetObjectiveDisplayed vMojaveGhost 20 1`. The stage stays 10. Most of them also
    run `SetStage vNiptonVulpes 10`.
  - Stage 20, set by the OnDeath blocks of Vulpes's scripts (SCPT 0x00137A14, 0x00162CAC,
    0x00165AF1) and by two lines that give the Mark of Caesar (INFO 0x0015B7A4, 0x00131F74).
- Boxcars' lines (INFO 0x001349B2, 0x001349B4, 0x001349AE) show objective 20 without
  completing objective 10.

So the objective is completed by meeting Vulpes, not by reaching the building. Its words,
"Recon the Nipton Town Hall", are the quest's own text.

## 2. Where Vulpes greets the player

The Nipton scene runs from VNiptonCodeBox (REFR 0x0016B097, base vNiptonCodeHolder, SCPT
0x0016B08D). The script's variables used below, by index: 5 bVulpesTalks,
10 bVulpesTrigger, 11 iVulpesAppears, 12 iVulpesLeaves.

1. Entering any vNiptonShowVulpesTrigger01 box (base 0x0016B090, SCPT 0x0016B08F; references
   0x0016B0AC on the south road, about 2,200 units short of the objective marker, and
   0x00171B8C, 0x00171B8D, 0x00171B8E on the other approaches) sets bVulpesTrigger.
2. With bVulpesTrigger set, once the player is within 2,500 units of VNiptonVulpesMeet01
   (XMarkerHeading 0x0013BF67, 545 units south of the objective marker), the code box
   enables Vulpes (0x0013BF5B; or 0x001547C2 when global 0x001599CC is 2 or 3) and gives him
   and the legionaries their walk out (package vNiptonVulpesTravel 0x0013BF76 to
   VNiptonVulpesMeet01). When all have been sent, iVulpesAppears is 2.
3. With iVulpesAppears 2, once the player is within 600 units of XMarker 0x0016B095 (at
   (-33155, -91760, 6785), 327 units from the objective marker), the code box adds
   vNiptonVulpesDialogueForce (PACK 0x0016B119) to Vulpes and sets bVulpesTalks. That
   Dialogue package targets the player, and its conditions want GetDistance to the player
   under 2,000, bVulpesTalks 1 and iVulpesLeaves under 1. The same package is second on
   Vulpes's own package list with the same conditions, so it cannot run before bVulpesTalks
   either.
4. The package's end script sets iVulpesLeaves to 1, and the Legion leaves.

So the forced greeting starts with the player at most about 930 units (600 + 327) from the
objective's marker, in front of the town hall. A player who walks up to Vulpes and talks to
him first, at the meeting point 545 units from the marker, gets the same greeting lines.
Either way the objective ticks there, before the player goes into the building. NVForever
runs these records as written. The smoke scenario `nipton-vulpes-recon-objective` checks
that the greeting does not start from the south road's trigger, and that it starts at
0x0016B095 and completes the objective. In its first run, Vulpes was enabled and walked to
the meeting point as the player reached the south road's trigger, and he did not greet for
the 27 s the player stayed there. Once the player was at 0x0016B095, his Dialogue package
started the conversation in the same frame. Its GREETING line 0x0013AC1B completed
objective 10 at the line's end, and the stage stayed 10 [observed: smoke run, 2026-12-10].

Whether the original's greeting starts at the same place, and whether the objective ticks
on it, is observer check 7010-nipton-vulpes-greeting-objective. Until that is answered the
claim that the original behaves this way is [hypothesis], read from its data.

## 3. What stops Booted, and Vulpes with it

Issue #7356 (player report): Vulpes came to talk in Nipton, had no greeting and walked off;
Talk did nothing. This section says why. Facts are [documented: FalloutNV.esm, read with
`fnvtool esm decode` and `fnvtool script decompile`] unless tagged otherwise.

- Every GREETING line Vulpes has at this point belongs to quest VNipton (QUST 0x00131E7C,
  "Booted"), listed in §1. VNipton is Start Game Enabled (DATA flags 0x11).
- A quest's lines are said only while the quest runs. StopQuest disables a quest's dialogue
  [documented: GECK wiki StopQuest, "Any attached dialogue will be disabled"]. NVForever
  holds such a line back as `Blocked::QuestNotRunning` (`crates/fnv-game/src/dialogue.rs`).
- VNipton's stage 35 (Fail Quest) runs `StopQuest VNipton`. Only two scripts set that
  stage, both in an OnDeath block: SCPT 0x001547BA on vNiptonSurvivorCaptive02REF
  (0x001349B9) and SCPT 0x00164753 on vNiptonSurvivorCaptive01REF (0x00164755). These are
  the two Powder Ganger captives at the Legion camp east of Nipton, near (6450, -73000) in
  WastelandNV, persistent, with the Decanus NVNiptonLegionaryDecanusREF (0x001547C1).
  Booted is about freeing them (their MenuMode blocks count `numhostages`; with two freed,
  VNipton's script sets stage 30, which completes it and adds Powder Ganger fame).
- The crucified Powder Gangers in Nipton carry SCPT 0x001547B9, which has no OnDeath block:
  killing them does not touch VNipton. Stage 70 (Fail Quest, no StopQuest) is set by the
  OnDeath of SCPT 0x00166F29 on 0x00134973.

So once either captive dies, VNipton stops, and when the player then meets Vulpes in
Nipton he has no line: his Dialogue package brings him to the player, finds nothing to
say, and he leaves with the Legion. Keep Your Eyes on the Prize's objective 10, which his
greeting lines complete (§1), stays open until his death sets vMojaveGhost stage 20.

In the report, both captives were dead before the player reached Nipton: the same
player's report from the camp 12 minutes earlier showed VNipton running and both captives
alive; the next, 6 minutes later, showed VNipton gone and both captives' bodies in pieces,
with the player's karma 200 higher and no other kill in between that would account for it
(+100 a kill of these Evil-karma men, as for the crucified men in the same game)
[observed: players' reports R-G6KVAZGW, R-A7RPRJFW, R-YP57BE9P; the deaths themselves fell
between the two logs]. Nothing in NVForever killed them on its own: on a new game they sit
restrained and unharmed at the camp, through a fight between the player and the Decanus
too [observed: smoke runs, 2026-12-12].

The smoke scenario `nipton-captives-death-stops-vnipton` kills both captives and checks
VNipton is stopped at stage 35 and that Vulpes then has nothing to say;
`nipton-crucified-death-keeps-vnipton` kills two crucified men and checks VNipton runs on
and Vulpes greets. Whether the original's Vulpes is silent in the same case is observer
check 7356-nipton-captives-stop-vnipton; until then it is [hypothesis], read from the data
and the StopQuest page.
