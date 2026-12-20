# Co-op: quest prerequisites for a guest's own save

NVForever's own design: the original has one player [design]. Companion to
`docs/design/coop-shared-progress.md` §3.3-§3.5.

1. **Rule** [design]. A stage the host sets is written into a guest's own save only if (a) the
   guest claimed it with the host (present, sharing, not sitting the quest's line out), (b) the
   quest's prerequisites hold in the guest's own game, and (c) continuity: every earlier stage of
   the host's path is done there or claimed. Otherwise the claim is skipped and logged
   (`co-op: the host set <quest> stage <n>: not claimed (<why>)`), so the own save never holds a
   quest at a stage its own story cannot reach. The guest keeps the XP and caps the host's
   completion pays (experience is never lost).
2. **Prerequisites are read from the data** [observed: read from every INFO record's conditions and result script and every QUST stage entry of the masters, by the own test `coop_prereqs_data` (needs `FNVLAB_DATA_DIR`) and `fnvtool coop prereqs`; it is a property of the whole table, so no single record is cited]. A quest's
   ways in are (i) the dialogue lines whose result script starts it (`StartQuest Q`, or
   `SetStage Q <its first stage>`), each asking what its conditions ask of other quests; and
   (ii) [design, new] the stage entries of other quests whose result script starts it the same
   way, each asking that stage done (and the entry's own conditions). Any way met is enough. A
   quest nothing here starts (a trigger, an object's or a quest's own script, the start of the
   game) asks nothing beyond continuity.
3. **What counts as done** [design]. The guest's own game as it was when it joined has the
   stage, or the stage was claimed with the host (in this session or one before) and waits in the
   character's ledger: the own game replays it before the quest's stages. "Completed" is met by a
   claimed stage whose entry has "Complete Quest" set. So quests progressed together in one
   session carry in the order they happened.
4. **Replay order** [design]. The own game replays the claimed stages in the order they were
   claimed across quests (`ClaimLedger::order`, one entry per claim); a ledger made before this
   replays quest by quest as it did.
5. **Missing prerequisites** [design]. The first claimed stage of a quest is turned down with
   `Prerequisite`; later stages of that quest fail continuity (`Missed(stage)`) and the guest is told
   once per quest that the host went on without it. Nothing of the quest is written.
