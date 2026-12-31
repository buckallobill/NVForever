# Luck at the casino games (blackjack, roulette, slots)

How the player's Luck bears on the Strip's casino games (#6600, #9923). Rules:
`fnv_game::casino` (`luck_level`), `fnv_game::slots::spin_with_luck`,
`fnv_game::blackjack::Table::luck`; the menus read the player's Luck as they open (nvf-minigames
`slots.rs`, `blackjack.rs`). The games themselves: [blackjack.md](blackjack.md),
[roulette.md](roulette.md), [slots.md](slots.md).

Sources: FalloutNV.esm and the nine other base masters (the CSNO records, GMSTs, LSCR, MESG,
AVIF and script records, read with `fnvtool esm decode`, `fnvtool esm inventory`,
`fnvtool script decompile` and a plain search of their text), the GECK wiki (owner's
export). The original game in play (§2). Nothing here
is read out of the executable.

## 1. What the data says

- **Luck influences the games, slightly.** The Luck loading screen (LSCR
  `LuckLoadScreen09` 0x0002B39D) says that Luck raises the skills and the critical chance,
  and that it also has a small effect on how gambling games turn out [observed:
  `fnvtool esm decode --edid LuckLoadScreen09`, FalloutNV.esm LSCR 0x0002B39D, its DESC].
  It is the only text in the ten base masters that ties Luck to gambling [observed: a
  search of their strings for Luck beside gambl/casino/blackjack/roulette/slot/odds]. A
  second loading screen, `CasinoLoadScreen01` (LSCR 0x00166D7B), says the casinos turn
  away players who win too much at the tables [observed: `fnvtool esm decode --edid
  CasinoLoadScreen01`, FalloutNV.esm LSCR 0x00166D7B, its DESC], which is the ban at the
  max winnings (blackjack.md §4), not a rule of play.
- **The Luck description does not mention it.** AVIF `AVLuck` (0x000003EE) describes
  Luck as raising the skills and the critical chance, and nothing more [observed:
  `fnvtool esm decode --edid AVLuck`, FalloutNV.esm AVIF 0x000003EE, its DESC].
- **No game setting.** No GMST of FalloutNV.esm names Luck with the casino games, and none
  names casino, gambling, blackjack, roulette, slots, chips, decks, bets or payouts; the
  only Luck GMSTs are the skill and critical ones (`fAVDCritLuckBase`, …) [observed:
  `fnvtool esm inventory`, the GMST Editor IDs].
- **No field of the casino record.** CSNO DATA holds the shuffle share, the blackjack
  payout, the reel stops, the decks, the max winnings, the chip, the winnings quest and the
  soft-17 flag (blackjack.md §2) [documented: schemas/fnv/objects.json, from xEdit;
  observed: all five casinos decoded]; nothing about Luck. The CHIP records are items; CDCK
  and CCRD are Caravan's decks and cards.
- **No script.** The four scripts of FalloutNV.esm that read or set Luck are not the
  casinos' (`GetActorValue Luck` once, `GetPermanentActorValue Luck` and `ModActorValue
  Luck` once, `SetActorValue Luck` three times) [observed: `fnvtool script decompile`]; the tables' and machines'
  scripts only open the menus (blackjack.md §1, roulette.md §1, slots.md §1).
- **The help messages say nothing of Luck.** `HelpBlackjack`, `HelpRoulette` and
  `HelpSlots` explain the rules; blackjack's says the dealer makes no choices of its own
  and always plays by the rule shown on the table, slots' that each reel stops at random
  [observed: `fnvtool esm decode --formid`, FalloutNV.esm MESG 0x00172094-0x00172096, their
  DESC].
- **The GECK wiki** export has no page on Luck and no casino page mentions it
  [observed: a search of the owner's export, 2026-12-09].

So the data settles **that** Luck counts; **how** and **how much** are not in the data files.
The original in play answers that (§2), and it is not slight.

## 2. What the original does

[observed: original FNV 1.4.0.525 as Steam ships it, the ten base masters, xNVSE 6.4.8, JIP LN
57.30, 2026-12-28: scripts opened The Tops' menus and pressed their buttons, bet 1, Luck set
with `SetAV` before each table opened and read back; 79,440 rounds, sizes and tests fixed
beforehand. The scripts, the plans and the printed counts:
[tools/capture/casino_luck](../../tools/capture/casino_luck/README.md).] The share of rounds the
player won:

| Luck | Slots | Blackjack, doubling on every hand | Roulette, the 16/19 split |
|---|---|---|---|
| 1 | 12.8% | 15.1% | 5.2% |
| 2 | 16.7% | 16.4% | 5.1% |
| 3 | 17.1% | 21.2% | 3.9% |
| 4 | 19.1% | 31.5% | 4.8% |
| 5 | 22.9% | 30.9% | 5.0% |
| 6 | 23.9% | 30.2% | 5.1% |
| 7 | 26.4% | 44.1% | 4.9% |
| 8 | 28.4% | 50.0% | 5.4% |
| 9 | 31.6% | 55.5% | 5.4% |
| 10 | 35.4% | 59.2% | 5.1% |
| rounds a level | 2,000 | 2,000 | 1,500 to 7,000 |
| a level (95%) | +2.35 points (2.15 to 2.55) | +5.17 (4.94 to 5.40) | +0.01 (-0.07 to +0.08) |

- **The menus say when Luck took a hand** [observed]: "You feel lucky." before a win and "You
  feel unlucky." before a loss. At the slots the first comes from Luck 6 up, with 2%, 5%,
  8%, 13% and 17% of the spins; at blackjack the first from Luck 7 up, the second up to Luck
  3, and neither at 4 to 6. At roulette every win from Luck 6 up says it, though there are no
  more of them.
- **Slots, counted again** [observed: the same setup, 2026-12-29, 90,000 more spins; with
  the ones above 120,300]. Every kind of win grows with Luck. "Lucky" is a win whose line opens
  with "You feel lucky.":

  | Luck | Spins | Lost | One cherry | lucky | Two cherries | Three alike | lucky |
  |---|---|---|---|---|---|---|---|
  | 1 | 8,000 | 6,950 | 950 | 0 | 85 | 15 | 0 |
  | 2 | 8,000 | 6,736 | 1,150 | 0 | 91 | 23 | 0 |
  | 3 | 8,120 | 6,726 | 1,249 | 0 | 123 | 22 | 0 |
  | 4 | 8,000 | 6,482 | 1,369 | 0 | 126 | 23 | 0 |
  | 5 | 10,180 | 7,856 | 2,092 | 0 | 200 | 32 | 0 |
  | 6 | 14,000 | 10,701 | 2,967 | 217 | 231 | 101 | 51 |
  | 7 | 14,000 | 10,394 | 3,188 | 579 | 262 | 156 | 100 |
  | 8 | 16,000 | 11,501 | 3,935 | 1,024 | 313 | 251 | 185 |
  | 9 | 14,000 | 9,524 | 3,787 | 1,480 | 275 | 414 | 349 |
  | 10 | 20,000 | 12,844 | 5,962 | 2,954 | 441 | 753 | 657 |

  Two cherries never say it. Two short formulas written down before the new spins came
  near them (within 1.7 points of the wins) and failed the test; the rule of §5 came
  after them.
- **Blackjack** [observed]: standing on the deal won 10.1% at Luck 1, 38.2% at 5 and 49.5% at
  10. The player's naturals went from 4% of the deals at Luck 5 to 15% at 10; the dealer's
  from 4% to 8%, 10% and 12% at Luck 3, 2 and 1.
- **Blackjack, counted again** [observed: the same setup, 2026-12-29, 29,700 more hands]. The
  share won, all counted hands together (3,000 to 9,000 a level doubling, 2,000 to 3,000
  standing):

  | Luck | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 |
  |---|---|---|---|---|---|---|---|---|---|---|
  | Doubling | 14.6% | 16.5% | 21.0% | 31.1% | 32.5% | 30.4% | 42.8% | 50.0% | 56.9% | 60.9% |
  | Standing on the deal | 10.6% | 12.5% | 20.8% | 39.1% | 38.8% | 38.9% | 44.6% | 46.4% | 49.1% | 50.4% |
- **Luck above 10 counts as 10, and a trait's Luck counts** [observed: the same setup and
  day, always at 9 AM, 2,000 spins and 2,016 doubled hands for each entry]. The trait is
  Early Bird (OldWorldBlues.esm PERK 0x012767, which adds 2 to every S.P.E.C.I.A.L. until
  noon):

  | Base Luck | Luck read back | Slots | Blackjack, doubling |
  |---|---|---|---|
  | 8 | 8 | 28.5% | 49.5% |
  | 8 with Early Bird | 10 | 33.9% | 62.3% |
  | 10 | 10 | 36.5% | 60.9% |
  | 10 with Early Bird | 12 | 36.3% | 61.0% |

  From Luck 10 to 12 the change is -0.3 points at the slots (95%: -3.2 to +2.7) and +0.1 at
  blackjack (-2.9 to +3.2); two levels below 10 are worth about 5 and 13.
- **Limits of the count.** The game was run about 28 times as fast as normal (`iFPSClamp`); at normal
  pace only Luck 5 was checked (300 rounds each of slots and blackjack: no difference found, one of 5 to 8
  points could be missed). It crashed in 228 blackjack stretches of 40 hands, none at Luck 5, always
  as cards were dealt after the 19th hand or later; they were played again. Hands 1 to 19, which no
  crash took away, give the same shares: 14.5%, 30.4% and 59.9% at Luck 1, 5 and 10, and 18-hand
  stretches 60.9% at 10. (The worst case, every hand not seen going against the trend: 27% at Luck
  1, 50% at 10.) Counts by Luck: the README named above. Red and the other roulette bets were not
  tried, nor Luck raised by items, nor another casino than The Tops.
- **Repeated by the maintainer** [observed: 2026-12-28, the same scripts (`run_repeat.py`), xNVSE
  6.4.9, JIP LN 57.30, on another PC; the output is in a comment on #10495]: 1,000 spins and 1,008
  doubled hands at each of Luck 1, 5 and 10. Slots 12.8%, 22.8% and 36.7%, blackjack 16.1%, 30.8%
  and 59.7%, none of the six a significant difference from the table above. The later counts and
  the tests of §5 and §6 were not repeated.

## 3. The level

The games go by the player's Luck held to 1-10: no more than 10 [observed: §2, Luck 12 pays as
10 does], no less than 1 (the range the game calculates S.P.E.C.I.A.L. with [documented: GECK
wiki GetThresholdedActorValue]), whole points only [design]. The current Luck counts: a
trait's bonus does [observed: §2], drugs, apparel and other perks likewise [hypothesis]. It is
read as the menu opens; the menu stops the game, so it cannot change during play [hypothesis]. The test aids' forced
outcomes (`NVF_PLAY_TEST_*`: stacked cards, a forced pocket, a forced line) are left alone.

## 4. Roulette

Luck does nothing: every pocket is as likely at every level [observed for the split of §2;
hypothesis for the other bets]. Every win from Luck 6 up opens with "You feel lucky."
[observed: §2] (`roulette::feel`), except at a shared (co-op) wheel, which says nothing of Luck,
as the other shared tables [design].

## 5. Slots

The rule [hypothesis; found in the counts of §2 and the pictures below, then tested on spins it
was not made from], `fnv_game::slots::spin_with_luck`:

1. **Plain odds**: each reel stops on one of 13 places, each as likely: 7 symbols and 6 blanks.
   One cherry comes on 19.7% of the spins, two on 1.6%, three of a kind on 0.3%.
2. **Below Luck 5** each level takes away 10% of the wins: at Luck 1 a win stands with a chance
   of 60%.
3. **From Luck 5** Luck deals the spin itself with a chance of ((Luck - 4) / 12)², 25% at Luck 10,
   always with the same shares: one cherry 62%, three of a kind 14%, two cherries 4%, lost 20%.
   From Luck 6 "You feel lucky." opens the line of 60 of those 62 and 13 of those 14, and never
   that of two cherries or of a plain win.

The test [observed: the same setup, 2026-12-29; `slots_rule.py` and `counts/slots-rule.txt` in
[tools/capture/casino_luck](../../tools/capture/casino_luck/README.md)]. The rule was written down with its numbers,
then 27,000 new spins were played at Luck 2 to 4 and 6 to 9: chi-squared is 27.0 with 29 degrees
of freedom (p 0.57), and no number was changed afterward. On 17,000 spins at Luck 1, 5 and 10
that it was not made from, but that had been seen when it was written down, it is 10.0 with 11 (p
0.53). On the 120,300 spins of §2, which it was made from, it is 53.7 with 40 (p 0.07). The
shares of the 44,000:

| Luck | Spins | Won | The rule | "You feel lucky." | The rule |
|---|---|---|---|---|---|
| 1 | 2,700 | 13.4% | 13.0% | 0 | 0 |
| 2 | 3,000 | 16.0% | 15.1% | 0 | 0 |
| 3 | 3,000 | 17.2% | 17.3% | 0 | 0 |
| 4 | 3,000 | 19.2% | 19.5% | 0 | 0 |
| 5 | 2,700 | 21.1% | 22.0% | 0 | 0 |
| 6 | 4,500 | 23.1% | 23.2% | 2.1% | 2.0% |
| 7 | 4,500 | 26.1% | 25.3% | 4.5% | 4.6% |
| 8 | 4,500 | 28.8% | 28.1% | 8.5% | 8.1% |
| 9 | 4,500 | 31.8% | 31.8% | 13.0% | 12.7% |
| 10 | 11,600 | 35.9% | 36.2% | 17.8% | 18.3% |

What the reels showed [observed: pictures at Luck 1, 5 and 10, 2026-12-29, of 2,998 spins and of
the wins among 6,000 more; they hold the game's art and are not in the repository]:

- A blank lies between each two symbols, 14 places in all. The blank just above the cherry came
  up only at Luck 1, on lost spins (88 of 899): there a cherry has stopped one place too far.
  At Luck 5 and 10 it never came, so 13 places count.
- A cherry pays on any reel, not from the left reel on.
- At Luck 10 about 2 pictures in 100 show one reel on another place than the prize says, nine
  lost spins with a cherry on the line among them. Why is not known.

NVForever's reels show two of each symbol and no blanks: the
kind of line is drawn by the rule, then one of the stops that show such a line, each as likely
[design]. A casino record with other reel stops than the shipped two of each symbol moves the
shares by as much as its reels make the kind likelier or rarer [design]. A shared (co-op)
machine spins at the plain odds of point 1 and says nothing of Luck: its host does not know the
guest's [design]. What the lines pay: [slots.md](slots.md) §3.

## 6. Blackjack

The rule [hypothesis; found in pictures of the cards, then tested on hands it was not made from],
`fnv_game::blackjack::Table` (`luck_looks_at`, `worth`, `Shoe::best_of`):

1. **Who**: from Luck 7 the player is favored, up to Luck 3 the dealer. At Luck 4 to 6 nobody is,
   and the other side's cards always fall as they come.
2. **What**: for each card of the favored side after its first, the game looks at as many cards of
   the shoe as there are levels between Luck and 5, picked at random, and deals the best of them:
   two at Luck 7 and 3, five at Luck 10, four at Luck 1. A hand of 2 or 3 gets its next card as it
   comes.
3. **The best card** is the one that makes the hand, in this order: 21, 20, 19, 18, 11, 10, 17, 16
   without an ace counted 11. All other totals are worth the same, and one over 21 the least. An
   ace counts 11 where it fits, and one already in the hand stays 11 for this comparison.
4. **"You feel lucky." and "You feel unlucky."** open the round's line when the favored side won
   and one of its cards was a better one than the first the game looked at, and made 10, 11 or 18
   to 20 of a hand of 4 to 9. Never with a natural on either side [observed].

No number in it is fitted, and the shoe is the casino record's (blackjack.md §2: at The Tops four
decks, shuffled once 35% are dealt).

How it was found [observed: the same setup as in §2, 2026-12-29, bet 2, Luck 1, 5 and 10: a
picture of the table at the end of each of 6,250 hands, read by a program that compared the cards
with each other; its totals agree with the result the menu showed on all but 11 of the 6,236
hands it could read. The pictures hold the game's art and are not in the repository]. Luck 5
showed plain cards on both sides. At Luck 10 only the player's cards after the first were better
than chance, at Luck 1 only the dealer's. How often each card came on each total gave the order.
How much oftener gave the number of cards looked at, four or five there; that it is one for each
level came from the 29,700 hands of §2, which were played at every Luck. The favored side's cards
after the first in the first two batches, 3,799 of them, fit the rule with a chi-squared of 227.5
with 220 degrees of freedom (p 0.35). The rule was written down then, and the 3,754 of the other two batches, read after
that, give 228.8 with 208 (p 0.15).

The test [observed: the same setup, 2026-12-29; `blackjack_rule.py`, `counts/blackjack-rule.json`
and `counts/blackjack-rule.txt` in
[tools/capture/casino_luck](../../tools/capture/casino_luck/README.md)]. After the rule was
written down, 17,820 new hands were played at Luck 1 to 10, a third each stood on, doubled, and
hit once and then stood on. All their results (naturals, wins, ties and losses, with and without
a line) were counted once, at the end: chi-squared is 85.9 with 121 degrees of freedom (p 0.99),
and nothing was changed afterward. On the 29,700 hands of §2, which helped to find the rule, it is
85.7 with 84 (p 0.43). Five stretches were cut
off because another program got in the way, four before their first hand and one after 14 hands at
Luck 10; they were played again. The shares of the 17,820, hands won and hands with a line:

| Luck | Standing | The rule | Doubling | The rule | The line, all hands | The rule |
|---|---|---|---|---|---|---|
| 1 | 10.3% | 10.5% | 14.1% | 14.4% | 18.7% | 19.5% |
| 2 | 13.0% | 13.3% | 16.3% | 16.7% | 15.8% | 15.1% |
| 3 | 19.5% | 19.7% | 22.9% | 20.8% | 8.5% | 8.9% |
| 4 | 37.5% | 38.5% | 32.5% | 31.1% | 0 | 0 |
| 5 | 36.9% | 38.4% | 31.5% | 31.1% | 0 | 0 |
| 6 | 38.4% | 38.5% | 31.1% | 31.1% | 0 | 0 |
| 7 | 44.4% | 44.2% | 43.6% | 42.8% | 5.6% | 5.3% |
| 8 | 46.0% | 47.7% | 52.0% | 50.7% | 10.3% | 9.7% |
| 9 | 48.1% | 49.9% | 56.6% | 56.6% | 13.7% | 13.2% |
| 10 | 51.5% | 51.4% | 60.9% | 61.2% | 16.4% | 16.1% |

Two rules before it failed such a test and were dropped. Test `luck_gives_the_originals_odds` holds
the hands won, `luck_says_so_as_often_as_the_original` the line.

- A shared (co-op) table plays straight: one dealer deals for every seat [design].
- With split hands Luck looks at each hand by itself, and one helped hand that wins is enough for
  the line, if the round wins chips [design: not looked at in the original]. A split keeps what
  Luck did for the dealer, which has both its cards by then [design].
- A surrender counts as a round the dealer won: up to Luck 3, "You feel unlucky." can open its line
  [design: no hand was surrendered in the counts].

## 7. Open

- Split hands, a surrender, and a hand hit more than once, for the player at a high Luck; blackjack's rule at a
  casino other than The Tops.
- Red, black and the other roulette bets; Luck raised by items; other casinos; normal pace at a
  Luck other than 5.
