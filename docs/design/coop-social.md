# Co-op social layer

The things players do with each other in a co-op session, on top of the network core
([coop-net-core](coop-net-core.md)) and world sync. Nothing here runs outside a session,
the emote wheel and pings included: in single player Emote and Ping do nothing (owner
decision 2026-11-28, #4875; `nvf_play::coop_tables::Tables::in_session`). Single player
is unchanged. Duels and trade are accepted as described below (same ruling). Every choice
below is NVForever's own [design] unless a line says otherwise.

The players' actions are reliable items of kind `nvf_coop::action::ACTION` (0x40), after
shared progress's 0x30-0x3F; legacy protocol 141 introduced them.

## Actions: how the games talk

- An **action** is a short message one player's game sends to the others: an invitation, a
  duel's signal, a trade's offer, a ping, the NPC a player is talking to. It rides the
  reliable stream as one item of kind 0x40, `nvf_coop::action::ACTION`. So every action
  arrives once and in order, and needs no new network message.
- Its layout, little-endian:
  - the kind byte;
  - a `game` byte naming the blob's layout;
  - the sender (255 from a guest);
  - a `table` (u32): whom or what the action is for;
  - the blob, at most 1024 bytes.
- **A guest's action** goes to the host. The host's guard checks it first (below), then the
  host stamps the sender's id on it. The host's game takes it and passes it on to every
  other guest (nvforever `coop/social.rs`). The sender byte a guest writes is never read.
- **The host's own actions** go to every guest. Every game gets every action and takes the
  ones for it (`nvf_play::coop_tables::Tables`).

### The host's checks (guard rules)

`nvf_coop::action::Actions` is a guard `Rule` for the item kind `ACTION`. In order, it:

1. parses the item;
2. requires a sender the host knows;
3. requires a `game` this build registered;
4. applies a token bucket per guest and per game;
5. runs the game's own check (nvforever `coop/social.rs`, `host_rules`).

A refused action is dropped and counted (`Session::guard_stats`). A guest's state is checked too: its emote is one of this build's catalog, in a phase there is (`coop/social.rs`, `EmoteBounds`). The game checks:

| game | rate (burst, per second) | check |
| --- | --- | --- |
| 7, the wheel's messages | 24, 12 | The blob reads as a wheel message. Its table is another player's id, not the sender's. An invitation carries the sender's own nonce (its id in the top 4 bits), at most one a second. Every other message names a duel or trade between the sender and that player that the host saw begin (it keeps at most two per inviter, the host's own included, and a new one forgets only that inviter's oldest); a thrown body's names one the sender is in. A duel's countdown is 2 to 7 s, its winner one of its two players or nobody, a thrown body's speed within 1000 units/s on each axis. A trade's items are ones a player can carry, their condition 0 to 1 and their mods in slots the item has; its counts at least 1, its prices 1 to 99,999 caps (0 declines), and a count times its price at most 2,147,483,647. A sale's groups of units add up to its count, each in the same bounds (magazine at most 4096, an owner the host knows). |
| 10, a ping | 4, 1 | The blob reads as a ping, for everyone. Its place is a cell or worldspace of the host's load order. Its point is within 30000 units of where the guest last stood. |
| 40, the NPC talked to | 4, 2 | Table 0, one reference: 0 (none), or a placed actor of the host's load order within 20000 units of where the guest last stood. |
| 70, a chat message's part | 48, 24 | The blob reads as a part (`nvf_play::coop_chat::Part`). Public: table everyone. A whisper: table the other player it names, not the sender. An overheard whisper is the host's alone to make. Never relayed: the host's game puts the message together, cleans it, cuts it at the lobby's `chat-limit` and keeps each sender's budget (4 messages, one more a second), then sends each player its own copy. |

## The interaction wheel (`nvf_play::coop_social`)

- Looking at another player in reach shows **Interact**. E opens a wheel in the weapon
  wheel's style with two slices: **Duel** on the left and **Trade** on the right.
- Picking a slice asks the other player. They answer with Y or N; Enter and Esc work too,
  and on a controller the buttons are Y and X. The prompt names the sender. An invitation
  lapses unanswered, and a busy player declines it without being asked.
- **Duel**:
  - Pistols only, and only with room: outdoors, with an open line around the challenger.
  - Both turn their backs a few steps apart, and a hidden countdown of 2 to 7 s holds both
    still.
  - An orange sweep (VATS mode's look) is the signal to draw. Each game judges its own shot
    against the other's body, and the challenger's game says who landed first.
  - No damage is done: the host drops hits on the opponent while the duel lasts. The loser is
    knocked down and thrown back in its own game; the others see it lying through its ordinary state,
    its body thrown there with the velocity its game told (`Msg::Thrown`), so it may land a little
    differently on each screen. The loser's camera follows the body from the winner's side until
    it is up.
  - A duel ends when either player goes. There is no stake (that is the minigames' piece).
- **Trade**:
  - Each player browses what the other carries and asks for items, on the barter menu's
    screen.
  - The owner prices each item asked for, and the asker buys for caps.
  - The caps are held until the owner answers, and given back if the owner cannot sell.
  - An item is asked for, priced and bought by its barter-menu row: a weapon or armour at
    one condition, with one set of mods. A damaged weapon and a sound one are two rows. What
    the owner hands over leaves its inventory as it is kept there (condition, mods, the
    magazine a weapon was put away with, the owner) and arrives the same, as a single-player
    transfer between inventories does; the buyer holds what arrives to bounds (a condition 0
    to 1, the weapon's own mod slots). An empty magazine (0 rounds) is a magazine, not no
    data, in the trade's messages and in a drop alike.
  - Each buy carries a deal number the buyer makes once; the owner settles a deal once (a
    resent or replayed buy is ignored, not answered), the buyer takes a sale or a refusal
    only for the deal it names, and the host passes a buy's deal once. A double press is not
    a second buy.
  - The count asked for can go down to 0: nothing moves and nothing is paid. A row asked
    for (not one bought) is withdrawn, and the owner is told with a request of 0 so its
    screen stops showing the ask.
  - The host forgets a session's deals when a session new to it starts under that nonce (a
    guest that left co-op counts its nonces and deals from the start again); it forgets the
    oldest deals first. The owner checks a sale as the host's rule does (groups add up, in
    bounds, mods in the weapon's slots, a known owner) before the units leave, so a sale
    the host would drop is refused, not half done.
  - A player's pickup of another's dropped item is the host's to decide: the game's own
    pickup puts it in the guest's inventory, the guest takes it out again and holds it, and
    the host's answer (`Loose::Granted` to the one that was first, `Loose::Refused` to any
    other) puts it back or drops it, so two players grabbing one item leave it with exactly
    one. If the link accepted the request, return the held units after 30 seconds without
    an answer or on disconnect. If a refusal arrives with no hold, remove only the matching
    units still available. A pickup in the same frame as the host's deletion goes to the
    host like any other. Negotiated games require feature 7761 revision 1 (see coop-net-core.md).
  - [design] Shared placed items and drops use the same pickup queue. On a stream restart
    or disconnect, discard unsent pickup requests and their held units. Cancel an expired
    hold before retrying its request. If the queue fills, defer new drops and cancel new
    pickups. The host still controls whether the item is available. A lost host or a
    stream change blocks pickups and carries until the guest receives the reset.
  - [design] Disabling a drop transfers nothing. A guest asks for a pickup
    on deletion. Taking back a drop still in the local queue cancels the drop.
    Once the link accepts the drop, hold the pickup under its local number
    until `Made` supplies the host number for the request. A departure waits
    for this hold too. If the wait ends before `Made`, no pickup request
    entered the link and the held units stay out of the save.
    The host does not answer a drop it refused. After 30 seconds without
    `Made`, return the units. If `Made` still comes, ask for the pickup with
    nothing held, so a refusal takes back only matching units still there.
    Older item and enable messages cannot restore the drop while the guest
    waits. Even after a timeout returns the held units for a request the link accepted,
    the guest waits for an answer or a stream restart before showing the item again.
    This includes a placed item with shared loot on. A repeated
    answer has no effect until another request uses that number.
  - [design] Before a guest's departure autosave, wait up to 30 seconds for outstanding
    holds to settle. When the host has gone or the wait ends, settle them as on disconnect
    before saving the inventory.
  - [design] The host repeats its drop assignments (`Made`) before the fresh
    sweep on a reconnect by the same guest run. A new run or a change of
    player in that slot starts without the previous assignments. Only a guest
    that agreed to the optional feature 10368 gets the repeat (see
    coop-net-core.md). An older guest would answer it with a pickup and the
    item could be lost, so it is told nothing again, as before.
  - [design] A guest's old player drops and NPC death drops stay in its solo
    save. Hide them while visiting so the player cannot take them into the
    inventory that goes back into that same save. On disconnect re-enable
    only drops hidden here that still match the saved reference and base.
  - [design] A guest sends new drops from its saved counter or the start of
    the guest range, whichever is higher. Local drops and placements skip
    occupied numbers. A host drop can reuse a deleted dynamic entry once
    no pickup, pending send or copy needs it. A live saved item keeps its
    number even if the drop has the same base. The guest uses its sent copy
    or makes a fresh local copy and uses the host's number on the wire.
    On disconnect the guest removes every copy of a host drop, mapped or not.
    This protection covers drops only. A host-made mine or activator can
    still change a saved item at the same number. After a load the host
    can reuse a drop number in either range. Until the new stream confirms
    a drop, its old copy stays hidden. A change of base retires the known
    host copy and its collision. No new message is needed, only feature 10368
    for the repeated `Made`.

## One conversation per NPC (`nvf_play::coop_talk`)

- Each game tells the others which actor its player is talking to (game 40), again every
  few seconds while the talk lasts.
- An NPC in another player's conversation offers no second one: E says "Wait for <name>"
  (`activate.rs`, `Action::HostOnly`).
- While the talk lasts only the players' hits hurt it (`fnv_game::combat::talk_guard`).
  With the host's setting **Players can kill NPCs in conversation** off, nobody's do.

## Name tags and pings (`nvf_play::world_marks`, `safe_zone`)

- Name tags show the other players' names over their heads, through walls. They fade between
  two distances (settings; both distances are lists of seven).
- A ping (Ping, unbound until the player binds it) marks what is under the crosshair for
  every player:
  - a diamond, the distance and the name;
  - fainter away from the crosshair, and kept at the screen's edge when off screen;
  - heard from its direction.
- Marks stay off the HUD's own pieces (`safe_zone`).
- Outside a co-op session Ping does nothing (owner decision 2026-11-28, #4875).

## Text chat (`nvf_play::coop_chat`, #8124)

- **Chat** (default Y, rebindable under Controls) opens a line at the screen's foot, the last
  few messages over it. Enter sends, Esc drops it; while it is open the keys are the line's.
  Not while a co-op question (an invitation) is up: Y answers that.
- The host's lobby row **Chat message length** (Social, 10 to 10,000 characters, 256 at
  first) is the limit. The host cuts a longer message; a guest cannot raise it. A hard cap on
  the wire (40,000 bytes, 45 parts) bounds what a peer can make the host hold.
- Chat text is untrusted: controls and the invisible characters that reorder text are
  dropped where it is typed, where the host takes it and where a game receives it, and it is
  only ever drawn as plain text.
- A public message shows over its sender's head for 4 s and a little more for each
  character (at most 12 s), wrapped and at most 6 lines, ending in "..."; the name tag
  stands above it while it shows. The sender has no stand-in on their own screen, so
  their copy appears above the crosshair once the host returns the accepted text [design].
- [design] **Whisper** (X) on the Social tab addresses the selected player. The host sends
  the whisper to both participants. Other chat peers overhear it once if the host places them
  within 210 units (about 3 m) of either participant in the same cell or worldspace.
- [design] Optional feature 6648 adds addresses for whispers over chat actions. The host
  reliably sends a roster (tag 255, one-byte count, then a slot byte, nonzero random
  little-endian u64 address and byte-length-prefixed wire name per chat player).
  Rotate the address on slot reuse or a new game run and resend on stream reset.
  A guest prefixes every whisper part with 254 and the selected address. The host
  checks both slot and address. Public deliveries to updated guests carry 253, the
  author's address (zero for a retired sender), and the same name format before
  the part. A delayed goodbye keeps its author. Links with 8124 alone retain public
  chat and host deliveries in their original format. Guest requests for whispers
  require both features. On Social, X and left click belong to the page even when
  rebound to Chat. The public Chat button remains clickable.
- [design] Each game logs every message its player receives, including whispers and overheard
  lines, under `logs/chat-YYYY-MM-DD.txt` in its own home, by local date. Controls and line
  separators cannot start another entry. Append each line with its newline, without a file
  size limit or a lock. Keep earlier days. Only the in-memory history stops at 1,000 lines.
- [design] The reliable stream delivers parts once and in order. A sender can reuse a number
  after a message is complete. When a player leaves, keep queued public lines and discard
  unfinished or queued whispers and overheard copies involving that slot.
- Negotiated per link as optional feature `8124` (`engine/nvf-coop/features/coop-chat.wire`):
  unpatched peers still join and play normally; `game::CHAT` is gated per peer on agreement.

## Emotes (`nvf_play::emotes`, nvforever `emote_play.rs`)

- Animations of the base game's own idles, played on the player's body for every player to
  see. The player's state carries the emote (`PlayerState::emote`).
- Holding Emote (unbound until the player binds it) opens a wheel of eight slots. The slots
  start as a default eight and are kept, one emote key per slot, in `emote-slots.txt` in
  NVForever's home. A screen to choose them is not part of this piece.
- A DLC's clips play only with that DLC loaded. No mod's clips are read.
- Only in a co-op session (owner decision 2026-11-28, #4875): in single player Emote does
  nothing and the wheel never opens; a session ending closes the wheel and ends the emote
  playing. Smoke: `emote-wheel-hosted` (a hosted lobby) and `emote-wheel-single-player`.

## Map heads and travel to a player

- [design] Every other player shows on the World Map and the Local Map as the same plain
  Vault Boy head, with its name. One out of touch or behind a loading screen is not drawn.
- [design] Indoors, the head on the World Map sits at the door outdoors into that interior,
  with "In <place>" under the name. An interior with no way outdoors has no head there.
- [design] Travel to a player starts from the World Map only (choosing its head asks the
  usual fast travel question); the Local Map's heads are for looking.
- [design] The trip ends 64 units to the player's right, facing the way the player faces.
- [design] The trip is refused when the player is down, out of touch, behind a loading
  screen, in a fight, in a conversation, or has fast travel turned off by a script. The
  answer is checked again when the question is answered Yes.
- [design] A player behind a loading screen marks its state as loading, so the host takes
  its stand-in, light and name tag out of the place it was last seen in at once, and the
  host's checks refuse its world actions (hits, unlocks, doors) as from an absent guest.
  Past 120 seconds of it, the host treats the player as out of touch until a state without
  the mark arrives.

## Explosions (`nvf_coop::repl::Blast`, nvforever `coop/replication.rs`)

- [design] Every player's game shows and sounds a blast the others caused: a projectile's, a
  throw's or a charge's (item kind 0x13, net `VERSION` 150), so a grenade or a missile
  that goes off in one game is seen and heard in all. Damage is not part of it: it already
  reaches the host's world as hits. The impact on the ground under it (the EXPL's data set:
  dirt, decal, sound) is not sent: each game picks it from its own ground when the blast
  arrives, as for its own blasts.
- [design] A guest runs none of the host world's scripts, so a script's blast (a
  `PlaceAtMe` of an explosion, which has no cause) exists only in the host's game. The
  host shares it like any other. [observed: FalloutNV.esm] The Boomers' artillery at Nellis is such a
  blast: the field's script (`NellisArtilleryScript`, SCPT 0x000FF29C) places the effect
  activator `FXNellisArtilleryStrike01` (ACTI 0x0016657C), and the script written for that
  activator (`FXNellisArtilleryStrikeScript`, SCPT 0x0016657D) places the explosion record
  `NellisArtilleryExplosion` (EXPL 0x001011C3) with a `PlaceAtMe`, so the blast has no
  cause actor. Read with the project's own tool: `fnvtool esm inventory
  <Data folder>/FalloutNV.esm` for the EditorIDs and FormIDs, then `fnvtool script decompile --schema
  schemas/fnv <Data folder> FalloutNV.esm --form 0x000FF29C` and `--form 0x0016657D` for
  which records each script places (issue #6189). The shell's flight is not part of this item.
- Authority: the host sends every blast its own simulation makes (its player's, its NPCs'
  and its scripts'). A guest sends
  only the blasts its own player caused. The host checks a guest's blast (the position
  finite and within 30000 units of the guest's feet by its last state, an explosion
  record when the host knows its forms), shows it and forwards it to the other guests,
  never back to the guest that sent it. A game that receives a blast only shows it
  (`ExplosionFx.own` false) and does not send it on.
- Limits: a guest's blasts are rate-limited by the host's guard to a burst of 24 and
  12 a second (a volley or a thrown handful, each with a water splash beside it).
- A placed mine goes off in the host's world alone, so its blast is sent like any other. For a guest's stand-in, the host trusts the guest's own clamped Explosives skill and Light Step flag (`Trap::Skills`, `CoopSkills::clamped`) rather than verifying them as a cheat check, since a guest's character is its own [design].
- A destructible's stage blast goes from the host to the guests, whose games follow the
  host's destruction stages and set off none themselves (required feature 5574,
  docs/spec-notes/destruction-stages.md §5). The missile and Meltdown legs are covered by unit tests only.
- A guest's Meltdown: the guest's stand-in holds no perks, so the guest's state carries
  `more_flag::MELTDOWN` (0x10, net `VERSION` 162) while its player has the perk. For an
  Energy Weapons kill by that guest the host gives off one Meltdown explosion at the killer's
  place and sends it to every game like any other blast.
- Single player is unchanged: `ExplosionFx.shared` only gates sending.
- No smoke scenario: the test guest (`NVF_COOP_TEST_GUEST`) has no window and causes
  nothing, so a hosted lobby can reach only the host's send (`replication: an explosion ...
  goes to N guest(s)`), not a guest's send or either game showing a blast. The pieces are
  unit-tested (the guard's rate, `check_blast`, which blasts are shared).

## A guest's hit on the host's world (`nvf_coop::net::HitView`, `nvf_play::combat::remote_hits`)

- [design] A guest's game decides its player's hits and sends each to the host, which applies
  it to the one world's actor. A hit carries what it was beyond its damage (required
  feature 7765 revision 1). The flag byte marks a sneak attack and, with required feature
  5574, a gas cloud and whether it is set alight. The hit also names the ammunition of a
  shot or its blast on an actor, the explosion, the weapon poison the hit gave, and where
  it struck with the way it was going. The host reads the rest from its own records.
- [design] The host rolls [Knockdown Chance](../spec-notes/coop-guest-knockdown.md)
  for a guest's qualifying direct hits on surviving NPCs, using the guest's
  reported perks at rank one and the weapon that made the hit.
- What the host does with it, as its own hit would: the weapon's object effect (or, for a blow
  with no weapon, the attacker's unarmed attack effect), the weapon's critical effect on a
  critical hit, a blast's object effect, the ammunition's fatigue damage (a bean bag takes
  fatigue), the effects' areas, the push on the body part struck (a kill's ragdoll falls
  the way the shot went) and what the scripts' hit blocks read (`GetHit3DData`,
  `GetHitExtendedFlag 7`). The same goes the other way: the host's NPCs' hits on a guest's
  player carry their effects, including a spent weapon poison. The host locates
  [NPC blows and shots without a posed part](../spec-notes/coop-npc-hits.md)
  on the guest's hit volume [design].
- [design] A blast's knockdown and its limb damage (the torso and the legs) are decided by
  the game that applies the hit, as for a blast of its own: by its own EXPL record's flags,
  the target as it is there and its own roll (`blast_knockdown`, `blast_limb_hits`). A
  guest's blast has them only with a weapon that can set that explosion off. A blast's hit
  fills the message's place with the blast's centre and its way with the push on that target,
  for the way the body is thrown. The layout is unchanged. A game that lacks the push
  direction throws a living target away from the shooter.
- [design] For blast effects on an actor, the host checks that the named round produces
  the explosion. Without a round any possible load counts. A kill or corpse gets
  [one shove](../spec-notes/coop-blast-shove.md) from an accepted centre within the
  host's explosion radius, with the force falling to zero at the edge.
- As before, the scripts' hit blocks read no place for a blast.
- The host's checks (guard rules): the ammunition must be one the weapon loads; the blast
  form must be an explosion and the poison form an item a player can carry; a point must lie within
  `BLAST_REACH` (30000 units) of the guest's feet, and is only used within `HIT_POINT_REACH`
  (768 units, [design]: a large creature's reach and about a second of a fast one's run) of the
  target, as the guest's copy of a moving actor is a little behind. The host first checks
  a blast's damage and centre against its explosion record, allowing for perks and target
  size. A missing centre or a failed check drops the blast hit. If only the tighter
  `HIT_POINT_REACH` limit fails, the damage still lands without a body shove.
  For an actor blast, both distance checks and the point limit use the host's
  ragdoll part nearest the centre when available. A direct hit with an unresolved
  weapon uses unarmed reach and damage bounds, and a blast the explosion's bounds. Both
  lose the ammunition effects [design].
  [design] A hit may deal 12 times its weapon's damage (times its projectiles and critical
  multiplier), and no weapon's limit is below 400. A melee or unarmed hit may deal more by what
  a sneak attack and the strongest power attack multiply it by in the combat rules, over the 2
  the 12 holds for a gun's sneak attack: 7.5 times with the usual settings, so 90 times its
  weapon's damage and at least 3000 (`checks::blow_raise`, #10437).
- An effect is only given by a weapon that can give it: a blast's effect only for a weapon
  that can set that explosion off (`blast_effect`), a poison only on a weapon that takes one
  (melee and unarmed, not a gun).
- Not carried [design]: the hit's projectile, the base weapon damage the scripts' getter
  reads, and an unarmed effect that needs a power attack. Those hits still land with their
  damage and their other effects.
- [design] A guest's hit on the weapon an NPC holds (#11002, `HitView::WEAPON`) goes to the
  host the same way, with the damage that comes off the weapon, and the guest's own game wears
  and drops nothing. The host checks it as any hit (the target an actor in reach, the damage
  within what the guest's weapon can do), wears the weapon its NPC holds, and drops it once
  when it breaks. For an NPC the host does not draw it is the weapon its simulation has
  equipped. A weapon that falls out of a living hand on the host, broken by anyone or let go
  with a crippled arm, is then every player's, as a death drop is (`RefState::player_drop`),
  and the guests near the NPC are told whose hand it left (coop-anim-sync.md, "A weapon out of
  the hand"). Another player's weapon is that player's own: a hit on it, a guest's,
  the host's player's or an NPC's in the host's world, does nothing, with Friendly Fire on or off.
- [design] The host tells a guest who hit it: a player by its puppet's reference (its id,
  the host's 0, added to 0xFE00C000; `attacker_out`), since the host's own number for a player, or for a
  stand-in, means another or nobody in the guest's game; anyone else by reference; 0 for
  nobody. The guest takes its own id for itself, and 0x14, which a host from before this sends
  for its own player, for the host's puppet (`hit_on_me`). The message's layout is the same.
- Single player is unchanged: the new fields are set on every hit (`HitInfo.ammo`, `blast`) but read only by co-op.
- Smoke: none yet (the test guest has no window); the pieces are unit-tested (the codec, the
  guard's checks, the host's checks, the effects, the push).

## Impacts (`nvf_coop::repl::Impact`, nvforever `coop/replication.rs`)

- [design] Every player's game shows and sounds the impacts the others' shots made: the spark
  or dust on a wall, the decal, the blood on an actor and the sound (item kind 0x18, required
  feature 7765 revision 1). Damage is not part of it: it already reaches the host's world as hits.
- The item: the IPCT form, the position, the surface normal (a unit vector, within a tenth;
  one that is not does not parse), the reference of the actor struck (0: a surface) and two
  flags (no spray, no decal). The way the shot went is taken as against the normal.
- Authority, as for explosions: the host sends the impacts its own game showed of its
  player's and its NPCs' shots; a guest sends only those its own player's shots made, to the
  host, which shows them and passes them on to the other guests, never back to the sender.
  The host leaves out two kinds, which the guests already show: where a flame, beam or
  flying missile landed (`launch_worth`; #7764 sends that flight whole as `Shot`, item kind
  0x16, and the guest's copy lands with its own impact), and a guest's stand-in's shots (that
  guest showed its own impact and sends it). Each impact has one source, so nothing is shown
  twice. A game that receives one shows it with no
  shooter, so no detection event rises, and does not send it on.
- Who sees it: the guests in the place of the sender and within `BLAST_SIGHT` (the replication
  reach) of the impact. Not stored: an impact that arrives while the game is not in play is
  dropped; a guest that comes later sees no replay.
- The host's checks (guard rules): the form not 0 and an IPCT record, the position finite and
  within `BLAST_REACH` of the guest's feet, at most a burst of 40 and 30 a second [design: an
  automatic weapon's shots]. Each game keeps at most 64 impacts between two sends [design].
- Not carried: the blood a shot leaves on the wall behind an actor (it shows no model and
  plays no sound; each game's own shot makes its own), and impacts the game makes outside the
  four places a shot, a blow or a splash is shown.
- The stream: every impact goes on the reliable stream, so an automatic weapon sends many a
  second [design: first version; the 64-impact bound and the guard's rate cap keep it
  bounded]. A full stream refuses the item and that impact is not shown elsewhere.

## Settings

The Co-op tab: `name-tags`, `name-tag-near`, `name-tag-far`. All three are greyed while the
Co-op switch is off. Their entries are in [settings-reference](../settings-reference.md).

## The Lobby menu (pause menu)

With Co-op on, the pause menu has a **Lobby** entry between Co-op and Photo Mode (the same
condition as the Co-op entry: the Co-op switch is on), also for a guest in a lobby. It opens the Lobby
menu (`crate::lobby::Mode::Options`; smoke `coop-lobby-page`, `coop-lobby-settings-page`), one menu
with three tabs; Back closes it to the pause menu. The Co-op screen has no Lobby button. What is on each tab is a row of the table in
`nvf_play::lobby_settings` (one place to add a setting):

- **Gameplay** (the host's): friendly fire (off by default), players can kill NPCs in conversation
  (`kill-in-conversation`), the difficulty lock, the V.A.T.S. style lock, asking before players join.
  The difficulty lock (`difficulty-lock`: Off, the five levels, or Custom; Off by default) applies the host's level to every
  player while a session is open: every player's own Difficulty rows, the host's too (the host owns the lock instead), are greyed and the lock's level is handed to the game
  each frame, and the player's own choice returns when the lock is Off or the session ends (single player is never locked). While the lock is Custom, the host's own three Custom rows (shown while its own level is Custom) stay editable: they are the numbers it sends; a guest's stay greyed.
  The V.A.T.S. style lock (`vats-style-lock`: Off, Classic, Mark and Fire or Real Time; Off by default) is the same for
  the V.A.T.S. key: while a session is open, every player's V.A.T.S. key starts the locked style, the host's too, and every
  player's own "V.A.T.S. style" row is greyed ("Set by the host."); the player's own choice is kept and
  counts again when the lock is Off or the session ends (`nvf_play::vats_classic::in_use`) [design: the fork owner
  2026-12-11]. The row uses the negotiated required wire feature `vats-style-lock`
  (issue #5257, revision 1, `engine/nvf-coop/features/vats-style-lock.wire`).
  A build without it refuses to join because it would drop the unknown lobby key and keep its own style.
  [design] A joining guest can start V.A.T.S. once the host's style row arrives, including when
  it says Off. The time slowdown setting follows the effective style while in the game.
- **Progression**: a guest's own switch, Quest Sync (and its Questlines): whether the host's quest progress
  also counts in the guest's own save (`quest-sync`; a guest in a lobby with a character has it as the Quest
  Sync button, the same answer). It does nothing for the host of an open lobby and is greyed there. The rest
  of Progression is the host's (party mode is on the Social tab, as a host row of its own, which does not need the
  guest's switch).
- **Social**: **Emotes** (the wheel's eight slots, a slot then its emote, each player's own, kept in their
  home: `crate::emotes::EmoteSlots`; the list scrolls with the cursor (Up/Down, Page Up/Down, Home/End,
  the mouse wheel), marks the emote now in the slot "(this slot)" and any other slot that has an emote
  (choosing it swaps the two); one press assigns and returns to the slots, Back/Esc steps out one level),
  and the host's games options (extra co-op games). Future settings go here.

Who changes what: the host edits Gameplay, Progression and Social's games options; they are kept in
`coop-lobby.ini` beside `NVForever.ini` so they stay as they are after a lobby closes, and new lobbies start
from them (`nvf_play::lobby_settings`). A guest sees the host's values there, read-only and greyed with "Set by
the host." (sent in `Effect::Lobby`). A guest changes exactly two things, both saved in its own home the same
way: its progression switch (`coop-lobby.ini`) and its emotes (`emote-slots.txt`). Voice chat and the name
tags stay where they are (the Settings page). The rows that were Settings rows on main (killing in
conversation, asking before joining) start from their old `[Settings]` line, once.
- **Extra co-op games** (`extra-coop-games`, off by default): the host's switch for every game NVForever
  adds that the original does not have (player against player Caravan, arm
  wrestling, drinking; later table and wheel games). The host's choice counts for the party: the host sends it
  (`Effect::Games`, when it changes and when a guest's stream starts), a guest sees it greyed and its
  own game follows it, and it is back to its own row when the session ends. Each added game gates on
  `nvf_play::extra_games::enabled` or `on`: with it off, its wheel entry, table props and prompts do not
  appear, and the host refuses a guest's message for it. The original's games are never gated.

## Shared loot [design]

The host's **Shared loot** row on the Lobby menu's Gameplay tab (`shared-loot`, a row of
`nvf_play::lobby_settings`; off by default). It rides the host's lobby rows to the guests
(`Effect::Lobby`), so a guest sees it greyed ("Set by the host.") and follows it until the session
ends. Issue #7762 (superseding #6567).

- **Off** (the default) gives each player their own copy. The host ignores shared
  opens and refuses outstanding container moves with the existing `Loot::Result`.
  The guest closes shared views and applies late answers only to the player's inventory.
- **On**: loot is no longer per player, for three kinds of thing, and what one player takes is gone
  for everyone while what one player puts in is there for everyone:
  1. **Items lying in the world** (placed items, a player's drops as before): a guest's pickup is
     asked of the host (`Loose::Took`, as for a player's drop). The host checks it (an item of the
     world, in the guest's space, within `TAKE_REACH`), deletes the reference, and its `deleted` flag
     goes to every player (`world_values`, `apply`) so it is gone on every screen, also for a player
     who arrives later or looks again (the host's area sweeps and the guests' digests send it). A
     pickup the host refuses, or that someone else made first, is given back (`Loose::Refused`).
     The host's own pickup reaches the guests the same way.
  2. **Items on bodies** (NPC and creature corpses): the host's body is the one copy
     (`nvf_coop::loot`, item kind 0x17, `nvforever`'s `coop::loot`).
  3. **Items in containers**: the same, the host's container is the one copy.
     [design] Stock and changes split large counts into steps of at most 65,535 before
     paging. Repeated rows for one item add up, even across pages.
- **Opening a container or a body.** A guest's game opens its menu on its own copy at once and tells
  the host (`Loot::Open`); the host checks it (a loaded container that is not locked, or an actor that
  is dead, in the guest's space within `LOOT_REACH`) and answers with what it holds now (`Loot::Stock`),
  and the guest's copy takes that up. If the host refuses the open (e.g. lock race, living actor, out
  of reach), it answers with `Loot::Refused` so the guest keeps its own local copy intact and
  read-only rather than wiping it. A body the guest's own game never gave a death item to
  (#6222) therefore shows the host's contents when accepted: the host's copy is the truth, whatever
  the guest's copy held. Closing an accepted open is `Loot::Close`.
- **A take or a put** is a request the host validates (the form is an item, the count is there, the
  guest is within reach) and applies to its one copy, answering the asker with what it applied
  (`Loot::Result`) and every other guest looking at the same container with the change (`Loot::Delta`),
  so an open menu follows. Guest puts are bounded by the host to `PUT_MAX` (1,000) total items per
  `Loot::Request`; any excess of a legitimate larger stack is returned to the guest's pockets via
  `Loot::Result` (`Fix::Player`), so nothing is silently lost. What the host's own player or a script
  takes goes to the guests looking at it too.
- **Two players taking the last item**: the host decides in the order the requests reach it. The
  loser's take is applied for nothing and its own game gives the item back, so nothing is doubled or
  lost. A take for more than is there is applied for what is there.
- **Late joiners and reconnects.** A container's contents are never kept by a guest across a session:
  it asks again each time it opens one, so it always sees the host's copy. A guest whose stream starts
  again is forgotten by the host and opens again. Deleted items of the world come with the host's
  area updates and the digest.
- **Switching it on or off during a session**: while Shared loot is on, the host's `deleted` flag is
  authoritative in both directions for placed world items (`deleted: true` removes items taken on the
  host; `deleted: false` restores the world copy after a refused guest pickup and keeps digests
  convergent). **Known limitation:** turning Shared loot on mid-session (or joining a shared-loot
  session with a save that already took world items the host still holds) restores those items on that
  guest's screen to match the host's world, so they can be taken again; turn Shared loot on before
  starting a shared run if strict one-time world loot is desired. Switching it off ends everyone's
  view of a container; each player keeps the copy they have.
- **Limits.** Shared-loot container moves carry only the base form and count. A worn or
  modded weapon put into a shared container loses its condition and mods in the host's
  copy. Another player taking it gets the plain weapon at full condition. #7781 (feature
  7761), now on main, carries `ItemData` on `Loose` for player drops and pickups.
  Carrying `ItemData` on shared-loot container moves is a follow-up.
  What the original's
  scripts see of a guest's take (an item-removed script, a theft's crime) is the guest's own game's, as
  before; the host's world applies the move as a plain add and remove, so a script on the container is
  not run on the host for a guest's take. A guest's put is checked for item form, wire count
  (`COUNT_MAX`), host per-request put cap (`PUT_MAX`, 1,000 total items per request, with any excess
  returned to the guest's pockets), and rate limit (burst 20 at 10/s); because the guest's own pockets
  remain local to its game, a forged guest could still inject up to `PUT_MAX` items per request within
  that rate limit.
- **Wire.** One new reliable item, kind 0x17 (`nvf_coop::loot::Loot`); the setting itself needs no
  wire change. Negotiated games require feature 7762 revision 3. The pickup grant carries
  the remaining count after a partial sale (see [guest services](../spec-notes/coop-guest-services.md)).

## How a staked darts or pool match ends (#5457) [design]

Each game moves only its own player's caps, so every seat has to settle alike.

- **One word for all.** The board's or table's owner keeps the match, decides how its stake ended
  and says it in its view (`coop_tables::StakeView::end`); every seat pays itself by that
  (`stake::End::pays`):
  - *won*: the winners share the pot;
  - *left*: a player who left loses its stake to the others, in equal parts, rounded down;
  - *back*: a player is gone without a word, and every player takes its own stake back.

  Only the seats the stake was agreed with count, each once; an end that names no seat
  gives every stake back, so no word of the owner's pays out more than the pot.
- **Gone without a word** is a player out of the session after the 120 s wait, or one whose game
  started again inside it: the new run comes from a save and never paid. The host sees a guest's
  game start again (`Event::Restarted`: a new token, or its states count from the start) and tells
  the other guests with a table view from that player for everyone, of one byte, the number of
  that restart. It says them all again to a guest whose stream started again; a number heard
  before does nothing. A guest's own message of that kind is refused.
- **A new host run.** A host that crashed and hosts again numbers its streams from a new random
  start, while a running one counts up by one for each Hello; so a guest finds it by itself
  (`Event::HostNewRun`). Every staked match still open is then off, the ones between guests too:
  what the old run was passing on is lost, and the new one may number the players anew. A
  number within 1024 of the old one, either way, is taken for the same run (a late frame, or
  Hellos the host heard meanwhile), so about one new run in 32 is not noticed.
- **The owner gone.** The seats then go by what the host passed on: the owner said it left (its
  stake is shared), its game started again or it is out of the session (every stake goes back).
- **Close Lobby at a guest's table.** While the host has caps at stake or a
  positive offer still open, leave the lobby running. The owner may already
  have paid a win whose view is on the way. Finish or leave the match, then
  ask to close again. There is no queued close to cut off the table's Leave.
  Ending split screen still closes its private lobby immediately.
- **The session over.** Every game takes its own stake back at once, and a guest's autosave
  waits for it (`leave::holds_for_stake`), so the save has the caps.
- **A lost link.** While a seated player's link is lost, a staked match takes no throw and no
  shot, so no pot is won with a stake that may never have been paid. Leaving still works.
- **The wire.** The table games' feature, 7767, is at revision 2: the stake in a table's view is
  part of its contract and has a new layout, and a build that settles by itself may not share a
  table.
- Fillet races keep their own rules.
