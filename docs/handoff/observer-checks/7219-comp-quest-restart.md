# Does a casino's floor manager come again with the next comp after the first?

Priority: P3
Needs: a save on the Strip with Ultra-Luxe chips (a few hundred) and the Ultra-Luxe never
played; a person at the keyboard, or the console; a screenshot of each comp line's
subtitle.
Spec: issue #7219; docs/spec-notes/blackjack.md §4 "The winnings quest".

**What NVForever does now.** Each casino's record names a winnings quest (CSNO DATA
`casino_winnings_quest`). Its script brings the floor manager to the player once per
winnings level, and every comp line's end script stops the quest (`StopQuest`); no script
in FalloutNV.esm starts it again, and nothing at all starts the Atomic Wrangler's or Vikki
& Vance's [observed: decompiled scripts, blackjack.md §4]. NVForever starts the casino's
winnings quest whenever the winnings level there is 1 or more and the quest is not
running (`fnv_game::casino::start_winnings_quest`) [hypothesis].

**In the original.**

1. Load the save in the Ultra-Luxe casino. In the console:
   `SetCasinoWinnings UltraLuxeCasinoData 3750` (JohnnyGuitar NVSE) or win 3,750 chips
   at the tables. Report whether the White Glove floor manager comes to the player with
   the Small Fry line ("fortune seems to be with you"), and the item given.
2. After the line, `sqv VCasinoCompsUltraLuxe`: report whether the quest is running.
3. Raise the winnings to 7,500 (console or tables). Does he come again with the Big
   Winner line? Then `sqv VCasinoCompsUltraLuxe` again: running or not.
4. At the Atomic Wrangler: win (or set) 1,250 chips there. Are the Small Fry items given
   (a sound and an item)? `sqv vCasinoCompsAtomicWrangler`: running?
5. If the console lets you tell: does the quest start at the level change only, or at any
   round played while the level is 1 or more (`StopQuest VCasinoCompsUltraLuxe` at level 2
   after the Big Winner line, play one losing round, `sqv` again)?

The answers say when the engine starts a casino's winnings quest, and whether NVForever's
"level 1 or more and not running" rule should be narrowed to a level change.
