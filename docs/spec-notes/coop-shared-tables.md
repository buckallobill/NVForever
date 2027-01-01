# Shared casino tables (co-op)

NVForever's own addition: the players of a co-op session can be at the same casino table.
The original game has no such mode, so everything below is design unless it says otherwise.
The first game on this layer is blackjack (rules: `blackjack.md`); the others are left
(§8). Code: `crates/fnv-game/src/blackjack/shared.rs` (the table), nvf-minigames
`coop_tables/blackjack.rs` (the messages and the host's tables), nvf-minigames `blackjack.rs`
(the menu), nvforever `coop/tables.rs` (the host's checks on guests).

## 1. What a player gets

- Walking up to a table and using it opens the blackjack menu as before; in a session the
  menu is **at the table**: the player *watches* a live view of the dealer's and every
  seat's cards, bets and chips, without joining [design].
- **Joining is between hands.** Between hands (before the first, or after one is settled)
  the player may sit with a bet (Join). During a hand the menu offers only leaving
  [design].
- **Starting a hand dealt-in everyone.** A player at the table who starts a hand (Deal)
  deals in every player at the table who can cover the least bet, seated or only
  watching, at the bet they sat with (or the least bet if they did not sit) [design: being at a table
  is being in its game]. No timed prompt exists.
- **Arriving mid-hand** is watching it; the next hand's Deal deals the arrival in, with no
  second prompt [design].
- **Leaving** between hands is at once and the others play on. A player leaving during a
  hand it is in is not stopped: the menu stays until its hand is settled (as the single
  table's Exit does); a player that is *gone* (link lost, left the session) has its hands
  stood by the host, and the seat goes with the hand [design].
- **One game.** The host decides every card; every viewer sees the same dealer, the same
  cards and the same result. **Each player's chips are its own**: a game takes its own
  player's bet and pays its own player's hands [design].

## 2. Who holds what

[design] When a guest leaves the session or starts over, retire its seats and
queued requests before admitting a new occupant of that number. Keep the other
players' results. A poker hand keeps its cards and stakes, but the old seat no
longer names a player. A replacement at a card table waits for the next deal.

[design] The host's game owns the table (`Shared`): the shoe, the dealer's cards and every
seat. A guest's game never shuffles or draws for a shared table; it sends an *ask*
(§4) and follows what the host *tells* (§5). The host's own menu uses the same path, with
the messages looped back in the same game. A table is named by its reference in the world;
a table whose script gives no reference is named by its casino. The host keeps a table
only while a player is at it (at most 16 tables, six seats: the host and
`MAX_GUESTS` guests).

The casino's rules (decks, share dealt, payout, dealer on soft 17) are the host's own
data's (`CSNO`, `blackjack.md` §2) [design: every install the host runs has them]; the
bet limits are those of the table's script, as the first player to walk up reported them.

## 3. The hands

[design] Each seat is played on a single-table `Table` (`blackjack.rs`) whose cards the host
stacks from the one shoe at the moment they are taken, so one seat plays exactly as the
single table does. Seats play at the same time, each at its own pace. A seat whose hands are
done *waits* (`Table::waiting`, shown as "Waiting for the other players..."); when every seat
dealt into the hand waits, the dealer turns its hole card and draws once, the same cards for
every seat, and each seat's table settles against them. The dealer draws when at least one seat
has a hand standing that is not a lone natural; a hand where every seat busted, surrendered or
holds a natural is paid without a draw, as at the single table [observed: `blackjack.md` §3
for the single table]. A natural is paid, with the others', when the hand is settled [design].
A dealer's natural ends the hand at the deal, as at the single table (blackjack.md §3): the
host stands for every seat and settles at once [design]. The seats' logs hold those stands, so
a game of a build that lets the player choose first follows them too.

The shoe is shuffled between hands when the casino's share is dealt, as for one player
(`blackjack.md` §3), and a deal that follows a shuffle says so (the menu plays the shuffle).

A seat that has not moved for 45 s is stood for by the host, one hand at a time [design: a
table must not wait for a player who stepped away].

## 4. Asks (guest to host)

A game's action (`coop_tables::game::BLACKJACK`; `table` = the table). Little-endian, a
tag byte first:

| tag | ask | fields |
|---|---|---|
| 1 | walk up | casino u32, least bet u32, most bet u32, chips u32 |
| 2 | sit | bet u32, chips u32 |
| 3 | start a hand | chips u32 |
| 4 | a choice | action u8 (hit 0, stay 1, double 2, split 3, switch 4, surrender 5), chips u32 |
| 5 | get up | none |

`chips` is what the player carries of the casino's chips, beyond those staked; the host
reads it to refuse a bet or a double the player could not cover and to show it to the
others. It never moves chips; a guest that lies about it only misleads its own game's
table, since each game pays only its own player [design]. The host's guard
(nvforever `coop/tables.rs`) drops an ask that does not parse, whose numbers are out of
bounds (least bet 1 to 1 000 000, most bet from the least to 1 000 000, chips to 10^9), that
names a table the guest has not walked up to (the host remembers one table per guest), or that
comes faster than a burst of 12 and 6 a second, and drops any table state a guest sends
(the host's words are the host's alone).

## 5. Tells (host to every game)

- State (tag 16): the round number, the phase (before the first hand, playing, settled), the
  casino, the table's rules, the dealer's cards (the hole card among them), and each player
  at the table: id, whether watching, sat or in the hand, whether leaving, bet, chips, and
  the seat's **log for this round**: its deal (bet, shuffle flag, its first card, the
  dealer's up card, its second card, the hole card), each choice with the cards it took, and
  the settling (whether the dealer drew, the dealer's drawn cards). Sent to every guest after
  each change, so a state is the whole table: one that is missed, repeated or arrives late
  changes nothing (a game keeps a state not older than the one it holds, by round and phase;
  the states it has not followed yet are kept in order, so two that come in one frame, a hand's
  end and the next deal, are both played). A seat may switch hands at most four times a round,
  which bounds its log.
- Refused (tag 17): a player was turned away (no such casino or no more tables; no place at
  the table; a start nobody at the table could cover).

A game follows its own seat by playing the log's steps, past those it has played, on its
menu's table with the cards given (`apply_step`); every other seat is played the same way
for display. So the menu's screen, sounds and chips are the single table's, and a viewer
that arrives mid-hand rebuilds the hand from the log. The biggest state (six seats with
full logs) is under the 1024-byte limit of an action; a test holds that
(`the_biggest_table_fits_the_blob`).

The log carries the hole card from the deal, so a modified game could read it. [design:
accepted: in a session of friends a table is not a stake between them, each player's chips
are its own, and a read hole card helps only that player's own hand.]

## 6. When a link goes

- A guest is gone from the host's table when the session no longer lists it: its hands are
  stood and the seat is let go with the hand (§1). The table is kept for the others.
- A guest that loses the host (the session ends) closes its menu; the bet of a hand it
  was in, taken from its chips, is given back [design]. The host that leaves ends the
  session for everyone, with the same result. The refund is kept, not settled as a loss,
  because a guest cannot tell the host leaving or a lost link (neither is its doing) from
  its own leaving, and a bet is the player's own chips, never another player's: no one is
  paid by a hand left unsettled, the guest gets back only what it staked on that hand (a double or a split included), and
  the host's table holds the hand as stood. (The Caravan's stake is different: it is paid
  to the other player, so a forfeit there is the loser's.)
- A guest that is turned away (the host's game has no such casino) sees the table's closed
  line and the menu does not open.

## 7. Checks

Tests: the table's state machine (`shared.rs`: watching, joining only between hands, being
dealt in by anyone's start, an arrival mid-hand, leaving, one dealer and shoe for all seats
with each seat's own chips, no draw when every hand is gone, hostile, late and repeated
asks, a full table, bounded logs, the follower's hands equal the host's); the wire (round
trips, every cut, bad cards and phases, the size); the host's guard (nvforever
`coop/tables.rs`); the systems with a host's game and a guest's game and the link stepped by
hand (`coop_tables/blackjack.rs`, `blackjack.rs`).
Not proven by them: two real game windows over the network (the session transport, the
rendering of the table with several players).

## 8. Left

Roulette (§9), slots (§10) and poker (§11) are on the same layer. Not on it yet: Caravan (the tables'
Caravan; the player-against-player Caravan of the interaction wheel is separate), darts,
pool, arm wrestling, the drinking contest and fillet. Pool, darts and fillet are run by the
mods' own scripts when those are installed, not by native code [design].

## 9. Roulette (shared wheel)

[design] Shared roulette and slots (§10) run at 1x for players and spectators regardless of Casino Speed, so the host sets the pace for each round.

NVForever's own addition, on the same layer. Code: nvf-minigames `coop_tables/roulette.rs` (the
messages and the host's wheels), `roulette.rs` (the menu), nvforever `coop/casino_tables.rs`
(the host's checks on guests). Game byte `ROULETTE` (2); the table is the wheel's reference in
the world (its casino when the script gives none).

- **One wheel, one ball.** Players of a session who open the same wheel are at it (six
  seats, 16 wheels). Each places its own bets as in the single menu; the bets stay each
  player's own (its own chips). Any player with bets down may spin; **the host throws the
  ball**: it picks the pocket and the spin sequence and tells both. Every game plays the
  same sequence and pays **its own player's** bets against that pocket; a player with no
  bets down watches the spin [design: being at a wheel is being in its spin].
- A first view with the ball already rolling shows that spin [design]. A seat outside
  the spin watches for free, even if it placed a bet locally before that view arrived.
  When the host reopens betting, a watcher goes straight to the resting pocket.
- [design] Use the bets the host locked when it threw the ball. An edit that
  crosses the spin in transit cannot change that payout. Wait for a seat before
  sending bets and limit a shared slip to the 24 spots the host can receive.
- [design] Play queued stakes once in order. Repeated views add no bet.
  Keep the first 16 pending spins. Ignore excess results and their repeats
  if a peer outruns that backlog. Check removable chips at debit time.
  If the stake is short, watch the shared spin for free without a payout.
- [design] Each visit gets a wrapping 16-bit number. Only a seat or refusal
  for this player's current visit can advance the menu. A new visit starts
  with an empty slip even if the old seat is still there.
- **Asks (guest to host).** Little-endian, a tag byte first: 1 walk up (visit, casino,
  least bet, most bet), 2 bets (u32 betting round, count byte and up to 24 pairs of
  bet-point index and stake), 3 spin (u32 betting round), 4 get up.
- [design] Send bets and Finish only for the betting round the menu has followed.
  The host ignores both if that round has ended, even after betting reopens.
- [design] Exit cancels unsent edits and Finish. When a slip has gone out this
  round, keep listening for seat removal or the locked result on the ordered
  stream. A seat already in the spin stays in the state through the throw, even if Leave came
  in the same update. Pay the locked slip once before closing. Retry a Leave
  that the rate limit may have dropped.
- **Tells (host to every game).** State (tag 16): casino, limits, the round (counts up at
  the start and at the end of a spin), betting or spinning, the pocket and sequence, and each
  seat's player byte, visit, flags (in the spin and finished) and bets.
  Refused (tag 17) carries the player byte, visit and reason (unknown casino or full).
- **Host checks.** The guard drops a blob that does not parse, limits not 1 to 1 000 000 with
  least no more than most, a bet point there is not, a point twice, a stake of 0 or over
  1 000 000, more than 24 bets, a total over 10^9, any state of the host's own words, an ask
  at a wheel the guest has not walked up to, and asks faster than a burst of 16 and 6 a
  second. The host's table takes bets only while betting, never above the wheel's own
  maximum, and spins only for a seat that has bets down.
- **A Finish Bet that was dropped.** The host's state says which seats have finished. A menu
  whose Finish Bet the host does not hold after 1.5 s lets the player press it again, and tells
  its bets again if the host does not have them either. One the host holds waits for the other
  players' bets (60 s at most) [design].
- **Left alone.** Alone in a session (or turned away), the menu plays as the single table.
  The ball's resting pocket, a spin's length and the pay-outs are the single table's.

## 10. Slots (shared machines)

Code: `coop_tables/slots.rs`, `slots.rs`, `slots/machines.rs`. Game byte `SLOTS` (3); the table
is the placed machine.

- **One player per machine; the host rolls.** A player sits at a machine as before; if another
  player is at it, the menu does not open ("Someone else is using that machine.") [design].
  A spin is asked of the host with the bet; **the host rolls the three stops** and tells them;
  the player's game takes its bet and plays them, paying its own line. A guest never picks its
  luck [design]. The host draws the line at the original's plain odds, without Luck
  ([casino-luck.md](casino-luck.md) §5, point 1), then one of the stops that show it: with each stop
  as likely and cherries paying on any reel ([slots.md](slots.md) §3) a spin would win 39% of the time
  instead of 22% [design].
- **Everyone sees it.** The host tells every game each machine in use (player, spins, stops,
  bet); a game draws the others' reels turning on the machines in the world
  (`slots::machines::track`), so a passer-by sees every player's spin and result.
- When someone joins or a reliable stream restarts, the host tells the occupied
  machines again [design]. A guest clears old watcher views on a stream reset
  and repeats its seat request or departure if needed. It never repeats a spin
  automatically. An unchanged count does not charge the player again.
- [design] A fresh menu waits for the host's zero before it can ask for a spin.
  A menu that stayed open keeps its count across a stream reset. A changed
  casino or bet limit starts a new visit even if the host missed the departure.
  When reopening the same seat with identical settings, a guest still waiting
  for zero repeats the departure before sitting again on a reset. The machine
  keeps its spin gap when the seat changes.
- [design] Keep the seated player's matching rolls in order through the win camera.
  While results wait, do not ask for another spin. Keep at most 64 unanswered
  bets (oldest retries expire first) and 64 results per visit. A snapshot can
  recover only the last line if the stream lost several rolls.
- **Asks.** 1 sit (casino, least bet, most bet), 2 spin (bet, chips carried), 3 get up.
- **Host checks.** Numbers in bounds (bet 1 to 1 000 000 within the machine's limits and the
  chips the player says it carries, which only misleads its own spin), a machine the guest sat
  at, at most one spin every 5 s per machine, 64 machines, a burst of 8 and 3 a second.

## 11. Poker (shared table)

Code: `coop_tables/poker.rs`, `poker.rs`. Game byte `POKER` (6). The table is the world's poker
table (or the casino's).

- **Gate.** The original has no poker, so shared poker is one of the games NVForever adds: it is shared only while the host's Extra Co-op Games row (Lobby page) is on; off, the table plays as alone [design, issue 5213]. Roulette and slots are the original's and are shared whenever co-op is on.
- **The row turned off at an open table.** The host lets its poker tables go, and each game at
  one plays on alone from there, as when the session ends: the hand on the table goes on with
  the same cards and stacks, the opponents and the seats of the other players choose by the
  opponents' rules, and the next hands are dealt by that game alone, from a shuffle of its own
  [design]. Turned on again, a table opened after that is shared; the one still open is not.
- **The host's table is the table.** Up to five players at the one table of the single menu,
  the seats nobody takes played by the opponents. A player that walks up sits at the next
  hand with its buy-in (100 to 200 caps, as alone); a player that leaves gets its stack back
  in its own game. The host leaves another seat's clock alone and folds a departed seat
  on its next turn, even if it could check. A hand can end before that turn, and an
  all-in seat has no more turns. An opponent can take the seat next hand [design].
- [design] The first state of a visit must name this player as waiting or seated.
  A retiring table can share its number with the next table, whose round starts at zero.
- **Waiting for a seat.** A waiting player watches the board, pot, bets, stacks and folds
  in the host's seat order. The menu gets no hole cards, deck or hand values, even at
  showdown. Only leaving is offered. Watching costs nothing and counts as no hand. If
  sharing ends, the watcher starts alone with its own buy-in [design].
- **Tells are the hand.** The host picks the cards on top of the deck of every hand, decides
  the opponents' choices, takes a player's only on its turn and legal, stands for a player
  that does not choose in 45 s, and tells the hand: how it began (seats, stacks, button, the
  cards) and every choice since, in order. A game plays them on its own copy of the table
  (`fnv_game::poker::Table`), turned so that its player is the bottom seat, so its screen,
  sounds and stacks are the single table's, and a game arriving mid-hand rebuilds the hand
  from the log. The log is bounded (110 choices, raises called past that) and with the whole
  table the biggest tell is under the 1024-byte limit (a test holds that).
- **Asks.** 1 walk up (casino, buy-in), 2 choose (fold, check or call, raise to, all in),
  3 get up (wrapping u16 request number). The guard drops invalid numbers, unknown
  casinos, host messages, choices at a table the guest has not approached and asks
  faster than a burst of 12 and 6 a second.
- **Getting up.** Exit cancels choices still in the menu queue and asks to leave before
  the host's next deal. The host can exclude a guest once the request arrives.
  [design] A seat still in the pot waits for a fold or the result before fading.
  A guest can still see a waiting place or a folded hand while the host has
  already posted its next blind. The host sends a departure acknowledgement
  (tag 18, player byte and the same little-endian u16 request number)
  after that update's states on the ordered stream. Wait for the matching
  reply before fading, with the same timeout [design].
  If sharing ends or the log stops advancing for a turn plus the deal interval,
  close with the last known stack. A blind already posted counts.
  Close settles the stack then known locally. Until sharing ends, the menu remembers
  one last deal across visits. On an immediate return it can show that deal to a
  waiting player without taking the old seat again. There is no final receipt
  for play reported after close or lost on disconnect [design].
- [design] Keep that last deal for each of the 16 most recently visited tables.
  A change of guest numbers in the same deal does not make the hand new.
  Retiring an owner also updates the seat label for watchers and players.
- **What a game can read.** The cards of the hand are in the log, so a modified game could read
  the others' hole cards [design: accepted, as the blackjack table's hole card].

Run in two windows on one PC [observed: 2026-12-24, The Tops, a build with this branch's
`afb46a68f6`]: hands 1 to 3 had the same table cards and the same stacks in both games; the same
run had one shared roulette spin (§9) and one slot machine used in turn (§10). Not run: two PCs
over a network, more than two players at a table, and the row turned off during a hand (a unit
test covers that for the host's game and for a guest's).

[design] Shared roulette, slots and poker require feature 5213 revision 3
(`engine/nvf-coop/features/casino-tables.wire`, actions 2, 3 and 6). Revision 1
lacked roulette visit numbers and the poker departure acknowledgement.
Revision 2 lacked the round on roulette bets and Finish. A peer missing this
feature or offering either older revision is refused at join.
Blackjack and matches use the separate feature 7767 (actions 1, 15, 16, 20–23).
