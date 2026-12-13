# Once the Legion camp's two Powder Ganger captives are dead, does Vulpes Inculta still greet the player in Nipton?

Priority: P3
Needs: a new game or any save before Nipton with Booted (VNipton) running; a person at the keyboard; the console.
Spec: #7356; `docs/spec-notes/nipton-vulpes-greeting.md` §3.

What NVForever does [documented: FalloutNV.esm; observed: smoke scenario
`nipton-captives-death-stops-vnipton`, 2026-12-12]:

- The OnDeath blocks of the two captives at the Legion camp east of Nipton
  (vNiptonSurvivorCaptive02REF 0x001349B9, vNiptonSurvivorCaptive01REF 0x00164755) set
  VNipton stage 35, whose result script runs `StopQuest VNipton`.
- Every GREETING line Vulpes has in Nipton belongs to VNipton, so with VNipton stopped he
  walks up on his Dialogue package (vNiptonVulpesDialogueForce), has no line, and leaves;
  Talk on him does nothing.

In the original:

1. On a save before Nipton, `GetQuestRunning VNipton` (expect 1).
2. Go to the camp (`player.moveto 1547C1`), kill both captives (`prid 1349B9`, `kill`;
   `prid 164755`, `kill`). `GetQuestRunning VNipton` and `GetStage VNipton` now?
3. Go to Nipton by the south road (`player.moveto 16B0AC`), then walk to the town hall.
   Does Vulpes come out and talk to you? If he walks up, what happens: a conversation (which
   line), a few words, or nothing? Try Talk on him.
4. Report the answers to 2 and 3, with a screenshot of whatever he does.
