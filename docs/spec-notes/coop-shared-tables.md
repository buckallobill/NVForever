# Shared casino tables (co-op)

NVForever's own addition: the players of a co-op session can be at the same casino table.
The original game has no such mode, so everything below is design unless it says otherwise.
The first game on this layer is blackjack (rules: `blackjack.md`); the others are left
(§8). Code: `crates/fnv-game/src/blackjack/shared.rs` (the table), nvf-play
`coop_tables/blackjack.rs` (the messages and the host's tables), nvf-play `blackjack.rs`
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

The same layer has no other game on it yet: roulette, slots, poker, Caravan (the tables'
Caravan; the player-against-player Caravan of the interaction wheel is separate), darts,
pool, arm wrestling, the drinking contest and fillet. Pool, darts and fillet are run by the
mods' own scripts when those are installed, not by native code [design].
