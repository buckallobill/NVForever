# In which order are shared lines tried?

`shared_order_survey.py` reads the DIAL records of the plugins given (nothing is written to
the game folder) and lists the topics whose shared lines (INFC / INFX,
docs/spec-notes/dialogue.md §1.2) come in another order under three rules: sorted by Info
Index and then inserted at it (NVForever until 2026-12-31), inserted at the index in stored
order (now), and stored order alone. Own lines and their quests come from `fnvtool dialogue
lines --all`; the pairs are read by the script, since fnvtool prints them only for a topic it is
asked for (`fnvtool dialogue topics --topic …`, `shared_info_list`: the way to check one of
the four below).

    python shared_order_survey.py FNVTOOL.exe CHECKOUT DATA_FOLDER OUT.json PLUGIN...

Run on 2026-12-31 with fnvtool and the checkout at 9181bc133e64, no mods, plugins
FalloutNV.esm, DeadMoney.esm, HonestHearts.esm, OldWorldBlues.esm, LonesomeRoad.esm and
GunRunnersArsenal.esm:

    21298 topics; 346 quest lists with two or more shared lines; 4 where the rules differ; 0 of them tell B from C; 4 with no own line

The four are FalloutNV.esm's 0x000000D2 (quest 0x0013FB6B) and 0x0014F545, and
OldWorldBlues.esm's 0x01014324 and 0x01014328 (prefix 03 instead of 01 in that load order).
What changes in each is in dialogue.md §1.2. OUT.json lists the stored pairs; it stays private, since
it holds the records' values.

## What the original says

The two Old World Blues topics tell the rules apart in one talk, Dr. Klein's second one. Each
run was played twice from the same save, with the same result both times.

| | Run 1: refuse, then shrug the fence off | Run 2: agree, never ask about the fence |
|---|---|---|
| Choices, in order | 0x01011311, 0x0101130C, 0x0101354D, 0x0101432C | 0x01011311, 0x0101130C, then agreeing (0x0101354B), the technologies, 0x0101432B |
| The choice in question | 0x01014324 | 0x01014328 |
| Sorted by index it would say | 0x01013559 (goes on as if agreed) | 0x010153F9 (opens the Sonic Emitter scene) |
| **The original said, 2 of 2** | **0x0101356E (asks for help again)** | **0x0101432F (first as stored)** |
| Choices after it | three, agreeing (0x0101354B) among them | 0x01014325, 0x010153DB, 0x010153DA |
| NVDLC03MQ01 / NVDLC03MQ02 | 10 before; 100 / 10 after agreeing | 100 / 10 after agreeing |

So the stored order counts, not the index, in both. Not tried: the two base-game topics, a
quest with own lines and shared lines stored out of index order (the data has none where it
would change the result), and
the elevator itself (NVDLC03MQ01's stage 100 script unlocks it).

How: December 31, 2026, 2:44 to 3:24 AM US Eastern, FalloutNV.exe 1.4.0.525 as Steam ships it
(SHA-256 3A87F92F011E5DC9179DDF733CF08BE2B39EA6E5B7A8A9E3A9A72DAFCC1B104D), xNVSE 6.4.8, no JIP
LN, no mods, FalloutNV.esm and OldWorldBlues.esm only.

1. From a test save, `coc NVDLC03ThinkTank`, `setstage 01002FCB 10` (NVDLC03MQ01), save as `owbtest0`.
2. Walk up to Klein (he starts the talk), any first choice, Mobius' speech, then the choices above.
3. `python owb.py go NAME X Y` picks the choice at a place on the screen, skips to the next
   list and takes pictures; `python play.py TRY REF N` repeats a run and stops if a list
   of choices looks different from the first try's. `getstage` for both quests after the refusal and
   after agreeing.

Sound must be on (volume 0 will do): with `bEnableAudio=0` Mobius' first line never ends. The lines were read
off the pictures by hand and matched to the INFO records' text. The scripts need
`NVF_ORIGINAL_TEST` (a folder with a copy of the game, `Game2`, and `off/owb`) and a small test plugin for xNVSE
that is not part of this repository: it runs the console lines it finds in `LuckDriver.in.txt`
(`!wait N` waits N frames) and logs them. It reads and changes no game code. The pictures are not here,
since they show the game's text.
