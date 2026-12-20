# GetIsPlayableRace

[documented] The [GECK wiki entry](https://geckwiki.com/index.php?title=GetIsPlayableRace)
is the source named by the checked-in catalogue (`schemas/script/functions.json`).
The catalogue describes opcode `0x10FE` and condition `254` as checking if the
calling NPC's race is playable. The wiki returned HTTP 403 during this check.
The Playable flag is bit 0 of `RACE DATA.flags`, the same field used by
GetRaceFlag.

[design] Use the seeded actor resolver to recognize a placed NPC, including a
resolved leveled NPC. Read the effective race through the same path as GetIsRace,
including player and NPC race changes, and use the current race record flag.

[hypothesis] Creatures (including resolved leveled creatures), other non-NPCs,
null or missing receivers, and NPCs with no valid race record read 0. These
edge cases have not been measured in the original game.
