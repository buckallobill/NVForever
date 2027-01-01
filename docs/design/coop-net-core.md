# Co-op: the network core

Status: built (`engine/nvf-coop`, `engine/nvf-play/src/lobby.rs`, `engine/nvforever/src/coop.rs`).
It is the first part of co-op, and the layer #3910 builds on: #3910 (the internet transport, Noise,
online codes, relays, join approval and Kick/Ban) goes on top of this part once it is merged. The
protocol here stays; only the transport underneath is replaced by #3910's, through the transport
seam below.

Tags as the charter asks. Everything here is `[design]`: co-op is NVForever's own, and the
original game has nothing to compare it with.

## Landing independent wire changes (#7432)

Everything in this section is [design]. No feature reserves a place in the merge
queue. A UI-only change needs no wire declaration. Keep actual dependencies
(for example, a new action that calls another PR's game logic) explicit.

* **Legacy branches only.** While shipping NVCO, keep exact matching. Assign
  the next unused byte at landing, after choosing the order. Rebase onto current
  main, reconcile IDs, field order, sizes, guard rules and tests, then rerun the
  affected co-op checks. Draft numbers are provisional. Never reuse a distributed
  layout's identity, including test builds. Do not wrap on exhaustion.
* **Cutover.** The negotiated family uses five ASCII bytes NVFCO followed by
  the kind. It cannot alias any NVCO plus byte, even an unpublished branch.
  The directory uses family 256, outside the legacy byte range. Leave both
  constants alone for feature PRs. Legacy and negotiated games cannot join each
  other. The directory can explain that mismatch, direct legacy packets drop.
  Nightly identity policy, load order and lobby admission still apply.
* **New feature.** Add one file under engine/nvf-coop/features with suffix
  .wire containing the dedicated issue number (nonzero u32), revision
  (nonzero u16, initially 1), and optional or required, separated by spaces.
  Voice retains ID 32. Never recycle IDs. Build discovery sorts declarations,
  rejects duplicate IDs and caps the offer at 128 entries. Change only the
  feature's revision when its own contract breaks. Check both merge orders
  against siblings touching the same codecs.
* **Optional.** Only for independent, safely omitted data. For example,
  item animation could use its own lane with no animation as the default.
  Do not append bytes to a fixed state record. Use kind 32, feature ID u32,
  payload length u16 and exactly that many bytes (at most 1024). Give the
  feature its own bounded codec and guard. Check agreement on send, relay
  and receive. Unknown or unselected lanes have no effect. Voice revision 1
  carries the existing voice body and defaults to silence.
  Story wait (6240, revision 1) carries the host's NPC (u32) and one guest ID
  byte per far player, at most five. An empty body clears the offer. Without
  agreement the scene is unchanged and no teleport is offered.
  Spatial subtitles (10723, revision 1) use one complete host snapshot
  when agreed and at least one line needs extra data. It has the kind 17
  sequence (u32), count (u8, at most 24) and 23-byte records, each followed
  by a u32 activator reference (zero for the speaker, 0xFFFFFFFF for an
  unshared activator) and a u8 in-range subtitle override (0 or 1). The body
  is at most 677 bytes. Both encodings share the host-only guard and sequence.
  Other snapshots, including clears and unnegotiated links, use kind 17.
  A guest cannot place an unshared activator. It skips spatial sound and
  spatial text there, retaining announcements and 2D playback.
* **Required.** Use for any change that must agree across the lobby, including
  authoritative item transfers or incompatible reliable records. Both builds
  must declare the same required ID and revision. This permits independent PRs
  to land in either order but deliberately refuses mixed gameplay semantics.
  Check for overlapping tags and layouts even with a declaration. Reserve a
  new core bit for incompatible changes to the common baseline itself.
  Companion packs (10346, revision 1) number each opening and page of moves
  and return the refused moves with the companion's stock. This changes the
  layout of four companion messages, `InvOpen`, `InvMoves`, `InvList` and
  `InvRefused` (`engine/nvf-play/src/coop_companions.rs`).

### Join contract

Integers are little-endian. Hello appends a binding offer after the player
name. Welcome appends the selection after the proof. Both use a nonzero u32
core mask, u8 count, then strictly increasing (u32 ID, u16 revision, u8 mode)
entries. Mode 0 is optional and 1 required. The current core is bit zero.
A host pins one core for the lobby, including reconnects and late joins.
After admission it checks that the guest offered that core and the same required
set. It selects the intersection of exact optional revisions per peer. A guest
consents to any valid subset by sending Hello and validates the selection
before accepting gameplay. A lost Welcome is retried via Hello. A mismatch
uses kind 41, refusal proof and u32 reason (zero for core, otherwise feature
ID), without allocating a slot. Full and banned remain separate outcomes.

Required feature 7452 revision 1 keeps family 256 and the Hello layout.
After admission and feature selection, a password-protected host sends
PasswordRequest (kind 43, u64 refusal proof) before assigning or reusing a
slot. The guest verifies the host and sends PasswordReply (kind 44, the Hello
body followed by a u64 password proof keyed by the guest token). The host
checks admission and the offer again, so it stores no pending join. A wrong
or empty password gets WrongPassword (kind 42, u64 refusal proof). The guest
verifies that refusal and stops joining. Lost packets retry via Hello.
Only the split-screen player authenticated by the local admission secret
skips this exchange. Network joins from loopback still need the password.

## What it does

- A host opens a lobby and up to five guests join it (`net::MAX_GUESTS`).
- Each game plays its own world, and each player's state reaches the others 20 times a
  second (`net::SEND_HZ`).
- A reliable, ordered stream (`rel.rs`) and the generic records it carries (`repl.rs`) are
  in place for the parts that share the world. Nothing uses them yet.
- What it does not do yet: draw the other players or share anything of the world. Those are
  the next parts, and they build on the hooks below.

## Off by default

- The Co-op switch (`nvf_play::lobby::CoopSwitch`) is a row of the settings page, `coop`
  (the Co-op tab), so it is kept in the settings file; it is off in a new home.
- While it is off:
  - the main menu hides Join Lobby (it takes no room in the column);
  - the pause menu hides its Co-op entry;
  - no socket is opened.
- The command-line flags that start a lobby come with the internet transport on top.

## The seam, and the interim secret

- No real transport is in this part: no sockets, no discovery, no lobby codes. A game
  hosting or joining says so on its screen; the internet transport that goes on top (#3910)
  plugs into the seam below. The tests carry packets in memory, or over loopback UDP
  (`seam::loopback`, test-only).
- `seam::Transport` carries datagrams: `send_to`, `recv_from` and `local_addr`.
- `seam::Admission` decides who is let in; `SharedSecret` is its interim implementation:
  - a 64-bit secret per lobby, from the operating system's random source (`getrandom`);
  - the host drops every Hello whose proof is wrong or 0;
  - the host's Welcome (and Full) carries a value keyed with the secret, the guest's token
    and its slot, and a guest takes no Welcome that does not check out;
  - a token rejoin is honoured only after the secret check.
- **This is an interim check until the transport is encrypted** (#3910's Noise handshake):
  the secret travels in the clear in the Hello, and the Welcome's check value is not
  cryptography. Both sit behind `seam::Admission`, which the handshake replaces.
- `Session::host_on` and `Session::join_on` take both a transport and an admission.

## The host checks every guest message (`guard.rs`)

All of it is sans-IO and tested on its own:

- **Who sent it:** the sender is the peer at the packet's address, never an id in the
  message.
- **Host-only messages:** Welcome, Full, Who and Names from a guest are dropped.
- **Rates:** each guest has a token bucket per message kind (`guard::default_rate`, changed
  with `set_rate`). An empty bucket drops the message.
- **States:**
  - Every number must be finite.
  - Feet must be within the world's bounds, at most `net::MAX_WORN` items may be worn, and
    the place must be one the host knows.
  - In the same place, a guest moves no faster than `guard::MAX_SPEED`. A jump is taken only
    after the guest keeps reporting from the new spot for `guard::SETTLE`, so a fast travel
    within one worldspace still goes through.
  - The weapon must be a WEAP, each worn item an ARMO, and the furniture a placed FURN
    reference, by the host's load order (`guard::FormCheck`, which `coop.rs` implements).
  - A form that fails is cleared, and the rest of the state is kept.
- **Names, looks and reliable frames:** names are cleaned, and looks and reliable frames are
  bounded.
- **The admit hook:**
  - `Guard::admit(from_id, kind, subject)` runs after the built-in checks and before any
    event or forward.
  - Later parts register a `Rule` per message kind, and per reliable item by its first byte
    (`Kind::Item`).
  - Rules see the guest's last accepted state (`Guard::last_state`).
  - The players' actions are reliable items of kind 0x40 (`action.rs`): their rule,
    `action::Actions`, checks each game's rate and blob ([coop-social](coop-social.md)).
- **Counts:**
  - Drops are counted per kind and reason (`Session::guard_stats`).
  - Each guest has a bad-message count, which a later kick policy will read
    (`Session::bad_messages`).

## Bounds

- `heard` and `sent`, the per-address traffic counts, keep at most `net::TRAFFIC_ADDRS`
  addresses.
- The reliable resend queue holds at most `rel::MAX_UNACKED` items. A full queue refuses
  (`send_reliable` returns false).
- Events waiting for the game are capped at `net::EVENTS_MAX`:
  - a newer state or look replaces the waiting one;
  - reliable frames are not taken while the events are full;
  - the overflow is counted;
  - the awards a guest did not acknowledge (`Event::Unacked`) come ahead of them, outside the
    cap: at most what the reliable queues held.
- Rate buckets are capped at `guard::BUCKETS_MAX`.
- Every list on the wire has a decode bound.

## The sneak lane (#8176)

[design] An optional kind-32 lane, feature 8176 revision 1 (`features/coop-sneak.wire`,
`nvf_coop::sneak`): the host's actors' knowledge of one guest's player, from the host to
that guest alone (`Session::send_sneak`), so the guest's sneak word and sneak attacks follow
the host's detection (docs/design/detection.md §12).

- Body: `seq` (u16, wrapping), `fighting` and `searching` (u32 references, 0: none), a u8
  count and that many u32 references, the actors with the guest in their Detected band, at
  most `sneak::DETECTORS_MAX` (64); a body whose length does not match its count, or a
  count past the bound, does not parse.
- Sent every `sneak::EVERY` (250 ms), once, never resent: the newest wins. A guest takes a
  view only when its number is newer than the last taken (`sneak::Receiver`; after 5 s of
  silence, any), and the waiting event is replaced by a newer one.
- Host only: the guard drops a guest's as `HostOnly` and counts it. Sent and taken only
  where both sides selected the lane; a guest of a host without it goes by its own rule.

## The players' cloaks (#10905)

[design] An optional kind-32 lane, feature 10905 revision 1 (`features/player-cloaks.wire`,
`nvf_coop::cloak`): each player's own Chameleon and Invisibility, which only that player's
game knows. The host's actors measure a cloaked guest's stand-in as they do the host's own
cloaked player (`Game::coop_cloaked`), and every game draws the others with it. V.A.T.S.
and the No Red Crosshair on Cloaked tweak treat a cloaked player as a cloaked enemy
(`Game::is_cloaked`, #10926); a player who may not be targeted at all stays so.

- Body: the player (u8), a number (u16, wrapping), Chameleon and Invisibility (u8 each, whole
  points, at most 255).
- A guest tells the host its own, the host every guest its own and, as it takes one, the other
  guests' (`Session::send_cloak`). The guard drops a cloak that names another player.
- Told at once on a change, `COPIES` times, and every second while on. One not told again for
  3.5 s is over. Nothing is sent while no player is cloaked.
- Not a bit of the player's state: an older build refuses a whole state with a bit it does not
  know. Where the lane was not agreed, the player counts as not cloaked, as before.

## Hits on held weapons (#11002)

[design] Optional feature 11002 revision 1 (`features/weapon-hits.wire`). It has no lane of its
own: with it the host takes a hit whose location is `HitView::WEAPON` (coop-social.md, "A
guest's hit on the host's world"). To a host without it a guest sends none, and that weapon
takes no harm from the guest.

## Writes

- Co-op writes through `fnv_install::guard_write` first, in the home (`fnv_install::EngineHome`):
  the switch is kept by the settings page with the other rows, and a later part writes the
  lobby's code for the host to copy.

## Optional join diagnostics (`#7719` optional feature `8016`) [design]

- `engine/nvf-coop/features/join_diag.wire` (`8016 1 optional`) carries optional pre-join
  version and active plugin load-order diagnostics over kind 32 extension datagrams (`<= 1024` bytes)
  without bumping `FAMILY` (`256`) or breaking compatibility with older peers that omit feature `8016`.
- **When both peers negotiate feature `8016`:** after `Msg::Welcome`, the host streams paged
  `DiagPacket::ProfilePage` packets holding its `nvf_build::describe()` version string,
  lossless FNV-1a 64-bit `load_order_hash`, truncation flag, and ordered plugin list (`<= 512`
  aggregate plugin ceiling with strict per-page header consistency); the guest validates build
  compatibility (`Build::plays_with`) and case-insensitive load order (authoritative lossless
  hash when wire display names exceed 128 bytes or counts are capped, plus duplicate-aware
  `diff_load_order`) before accepting `Event::Welcomed`, sending `Msg::Bye` and emitting
  `Event::JoinRejected(JoinError)` on mismatch. Alongside `Msg::Incompatible`, a host whose
  peer offered feature `8016` may also send an admission-proved `DiagPacket::HostBuild` packet so
  protocol or required-feature refusals display the host's build version.
- **Online fallback:** `nvf-signal`'s `CreateLobby` and `LobbyInfo` carry an optional
  `#[serde(default)] plugins: Vec<String>` list alongside `load_order_hash`; when a matchmaking
  server or host omits `plugins`, the guest falls back to comparing `load_order_hash`.
- **Modal popup (`engine/nvforever/src/coop/error_dialog.rs`):** failed joins keep
  `Joining::Failed(summary)` and `#6312`'s in-world notification intact while opening a
  dismissible Bevy UI dialog (`FormOver` / `FORM_Z`) showing missing/extra/out-of-order plugins
  (capped at `DIFF_CAP = 8` per section), exact host/guest builds, and actionable connection hints.

## Optional out-cold actors (`#9276` optional feature `9276`) [design]

- `engine/nvf-coop/features/out-cold.wire` (`9276 1 optional`), `nvf_coop::out_cold`: a
  host-to-guest snapshot on the kind-32 lane, independent data that can safely be left out.
  Body: a wrapping `u16` seq, a count, then up to 64 actors strictly by reference, each a
  `u32` reference and a flags byte (bit 0 SetUnconscious's flag set in the host's game,
  bit 1 the host's compass gives it no mark; no other bit, never none). 323 bytes at most.
  The guard refuses one from a guest (`HostOnly`); a guest keeps only the newest
  (`newest_only`, plus a seq check that drops repeated and late copies). Links that did not
  negotiate it send nothing.
- Host (`engine/nvforever/src/coop/out_cold.rs`): every 0.25 s, per guest, the living,
  present actors in that guest's area with a flag, the 64 nearest; a changed list goes at
  once `COPIES` times, an unchanged one once a second. Players' actors are left out.
- Guest: listed unconscious actors get SetUnconscious's flag on its copy (no fidgets, no
  Conscious Loop, no fight, as on the host) and lose it when no longer listed; listed
  off-compass actors get no compass mark (`nvf_play::compass::CoopOffCompass`). No snapshot
  for 3.5 s (an older host, the host lost): the guest's own game decides again.
- Known limit, from before this lane: an actor out cold in the guest's own save but awake in
  the host's world stays out cold on the guest. The guest takes off only flags it put on; a
  snapshot cannot tell an awake actor from one out of the area or past the nearest 64.

## Optional repeat of drop numbers (`#10368` optional feature `10368`) [design]

- `engine/nvf-coop/features/drop-repeats.wire` (`10368 1 optional`): no message of its own.
  A guest that agreed gets the host's `Loose::Made` for each of its drops again when its
  reliable stream starts again, since the first one may have gone with the old stream. It
  ignores one it has already had (docs/design/coop-social.md).
- A guest without it reads a second `Made` as "picked up before the host made it" and asks
  for the item, which can then be lost for everyone. The host repeats none to it.

## Optional angles of a placed blast (`#10059` optional feature `10059`) [design]

- `engine/nvf-coop/features/blast-turn.wire` (`10059 1 optional`): the reliable blast item
  (`nvf_coop::repl::Blast`) may end in three more `f32`, the angles of the turned reference
  a script placed the explosion at (docs/spec-notes/explosion-effects.md §10). A blast
  without angles is byte for byte the item of older builds, and both parse.
- The angles go only to guests that agreed to the feature; the others get the same blast
  without them (`Session::send_reliable`), as with the award number of feature 8652. A guest
  sends none: only its own player's blasts leave its game, and no script placed those.

## A guest's items through the traps (`#10904` optional feature `10904`) [design]

- `engine/nvf-coop/features/item-crossings.wire` (`10904 1 optional`): one more message of
  the reliable trap item (`nvf_coop::repl::Trap::Crossed`, tag 6): the trap's reference and
  the item's, each `u32`, neither 0 nor the same. Guest to host only.
- The guest sends it when an item it dropped, carries or has just let go of comes into the
  volume of a trap's model in its game, at most once a second for a trap and an item. A drop
  is named by the number the host gave it, so one that falls through a trap goes to the host
  at once, not when it lies still, and the message follows the host's answer. That holds
  too for a drop that keeps its own number in the guest's game because the host's is taken
  there (#10368). A drop taken back before the answer is not told of, and a new stream or a
  departure forgets what was waiting.
- The host takes it for an item and a trap loaded in the guest's space, the guest and the
  item within 2,048 units of the trap (`coop::checks::crossed`), when the reference named
  has a trap's volume. The item then enters the trap once, unless the host's own copy came
  into it within the last second.
- **An older peer.** The feature is optional, so both still play together. A guest with an
  older host sends nothing and its drops go when at rest; a host with an older guest hears
  nothing. Either way it is as before: a guest's item through a tripwire sets nothing off.
