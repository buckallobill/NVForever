# Co-op: Listen to Conversation

Co-op [design]: while a player talks to an NPC, the others' normal interact prompt on that
NPC (and on the player) turns to "Listen to Conversation". A listener watches from the
speaker's perspective, with the zoomed-in dialogue camera and its blur, sees the line and the
choices, and votes on what to pick with a Vault Boy head and their name, shown to
the speaker. The pick is the speaker's. While someone listens, their skills count as the
speaker's: any skill they have higher counts in the speaker's skill checks.

Code: `engine/nvf-play/src/coop_listen.rs` (wire, both sides, view, camera),
`crates/fnv-game/src/coop_listen.rs` (the skill boost), the host's checks in
`engine/nvforever/src/coop/social.rs` (`Listen`). Co-op only; nothing changes in single
player.

## 1. Who is authoritative

A player's conversation runs in that player's own game (`Game::dialogue`; `coop_talk` tells
the others the actor). The speaker's game is the authority for it: it alone applies a
choice, it evaluates the checks, it sends what listeners see. The host relays the messages
as it relays every table action, so a guest can listen to a guest, a guest to the host and
the host to a guest. Nothing in the host's world changes hands: the listener only watches.

**Party mode** (`crate::coop_party`, docs/design/coop-quest-sync.md §8): a guest's
conversation runs in the host's world, and the guest's game shows it (`Game::party_reply`
puts the lines and choices in its `Game::dialogue`). The guest's game is still the one its
listeners join and the one that sends them the view; the host only builds the list. The
listeners' skills reach the host in a message of their own, after the guest's own values and
before each request (`Game::party_set_listeners`; the host's lines' checks read them, a result
script reads the guest's own values), and when a listener comes or goes the
guest asks for its list again (`Request::Refresh`, `Game::party_refresh`), which the host
builds from the same line with the new values, saying nothing and running no script. The
choices stay on screen and can be picked meanwhile; a refresh the host was too busy for or
did not answer is asked again. The
host's own listeners lend to the host's own conversation only: a guest's run on the host
sets the host's boost and offered line aside (`Game::party_swap`).

**On the wire** the game is the optional co-op feature 5218, revision 5 (nvf-coop
`features/coop-listen.wire`, #7719; revisions 1 and 2 were test builds of this feature and are
not used again; until 4 the Party mode message below was number 10, now another message's). A
build without it joins, and nothing of it goes to or is taken from such a build:

- `LISTEN` messages (§3) are sent, relayed and read only between games that agreed to the
  feature (`Tables::listen` on each side, `Tables::listen_peers` on the host).
- The guest's `Stats` message in Party mode is the one it was before. What the listeners lend
  goes in party message 13, `Listeners`, only to a host with the feature, and the host takes it
  only from a guest with it:

  | Bytes | Field |
  |---|---|
  | 1 | the message's number, 13 |
  | 4 | the request's sequence |
  | 1 | 1: this is the request to build the list again; 0: the request follows |
  | 1 | how many values, at most 40 |
  | 6 each | actor value (2), its number (4, a finite float) |

  Numbers are little-endian and nothing follows the last value. A `Stats` message says nobody
  listens, and a `Listeners` message after it says who lends what, so a guest that sends none
  has no listeners.
- A player whose game lacks the feature is no listener and is not listened to [design]. The
  host tells the others of it (`Open { open: false }` under that player's id, every second), so
  the prompts of §2 stay as in the "Before" column on that player and its NPC. Under a host
  without the feature that goes for every player.

## 2. Activation

| Looking at | Before | Now, while that player talks |
|---|---|---|
| The NPC another player talks to | "Wait for <name>" | "Listen to Conversation" |
| The other player | "Interact" (wheel) | "Listen to Conversation" |

`Action::Listen { player }` (`activate/outcome.rs`). On the player, it replaces the wheel
rather than adding a slice: invitations can't be answered from inside a conversation
anyway. No new control: it is the interact control that prompt already uses.

## 3. Messages (`coop_tables::game::LISTEN`, 0x58, table actions of the social kind 0x40)

| Message | From → to | Table | When |
|---|---|---|---|
| `Join { skills+S.P.E.C.I.A.L. }` | listener → speaker | speaker id | at once, then every 1 s (heartbeat) |
| `Leave` | listener → speaker | speaker id | Menu Mode, or any end below |
| `Vote { actor, list, topic, line \| none }` | listener → speaker | speaker id | Enter/Space/E/click/number; same again takes it back |
| `View { actor, through, list, line, choices, votes }` | speaker → listeners | speaker's id | on change, and every 0.5 s |
| `End` | speaker → listeners | speaker's id | conversation over, or its switch turned off |
| `Open { open }` | every player → all | own id | its switch: every 1 s while off, once when back on |
| `Open { open: false }` | host → all | that player's id | a player whose game lacks the feature: every 1 s |

The host's rule on the listeners' skills is a Lobby row (§8): it reaches the guests with
the host's other rows (`Effect::Lobby`), not as a message of this game.

A view carries each choice as (topic, line, flags, tag). The listener's game has the same
data, so it works out the text itself. The tag (for example `[Speech 50]`) comes as the
speaker's game made it, with the boosted numbers. The tag is cut at 40 bytes, and a view
carries at most 16 choices and 8 votes, so it fits one action (`nvf_coop::action::BLOB_MAX`,
unit-tested).

### Host's checks on a guest's messages

`Listen` in `nvforever/src/coop/social.rs`, after the guard's parse, size and rate (a
burst of 12, 6 a second): the message reads and re-encodes to the same bytes (so no list,
tag or vote count past what a game writes); a listener's message is for another player; a
speaker's (view, end) is under the sender's own id, and a view only while the sender has told
the host it talks to that actor, with a line or choices (not both) and votes by real players
for choices it lists; a vote names both its topic and its line, or neither; a join lends
each skill and S.P.E.C.I.A.L. value once, finite, 0 to 255; an `Open` is under the sender's
own id. A guest's `Listeners` (game `PARTY`, §1) has the same bounds on its values and is
checked with its other party requests (`Party`). Tests in the same file.

### Controls and voting

[design] While listening, chat takes input first. A shortcut bound to active
push-to-talk stays with voice. Other keys can still vote while talking.
Listeners stay in play and use the regular choice buttons even with touch
enabled. While a speaker has listeners, the tile menu yields to the menu
that draws voters. The native touch menu uses the same voter pictures.

### Each player's switch

"Listen to Conversations" (`listen`, on by default) is each player's own, a row of the Lobby menu's Social tab
(`crate::lobby_settings`, a `player_switch`: a guest edits its own, the host does not send it, and unlike the quest
sharing answer it is not greyed for the host, who uses it too). Off, that player is not offered the prompt and no one listens to it: its
game answers a `Join` with `End`, ends any listening when turned off, and sends `Open
{ open: false }` every second. The others' prompt on it (and on the NPC it talks to) stays
"Wait for <name>" (`gate`) until no closed `Open` was heard for 3 s or an open one comes.

## 4. Ending cleanly

| Case | What happens |
|---|---|
| Speaker's conversation ends | `End` sent; listener stops at once |
| Speaker disconnects | listener stops when the speaker leaves `Tables::names`, or after 3 s without a view |
| Listener disconnects | speaker drops them after 3 s without a heartbeat, or when they leave `names`; their skills leave the boost and the choices are rebuilt |
| Listener's own game starts a conversation, listener is downed, or a loading screen comes | listener stops and sends `Leave` |
| Late join (a player who joins the session mid-conversation) | sees the prompt on the speaker or the NPC like anyone else; `Join` is accepted at any time |
| `Join` arrives after the conversation ended | speaker answers `End` |

## 5. Listener view: camera and blur

Not a big change. The zoom (`dialogue_zoom::track`) and the depth of field
(nvforever `imagespace.rs`) both work from "an actor's face plus the camera's position":

- `ListenCamera.now` holds the actor, and the eye at the speaker's puppet:
  `feet + EYE_HEIGHT`, moved 16 units toward the NPC so the puppet's head and hat stay out
  of the frame.
- `track` takes that conversation when this player has none of its own: same framing, the
  distance measured from that eye, no third-person camera travel, and no turning of the
  player.
- `coop_listen::place_camera` runs after `control::place_camera` and `free_cam::fly`. It
  moves the camera to the eye and aims it at the face, eased by `zoom.blend()` both ways,
  so going in and coming out look the way the speaker's own do.
- The face framed is the actor's drawn head, as in a conversation of the player's own: the
  top of the hit volume is not where a seated or leaning actor's head is.
- The DOF focus is the distance from the camera to the face, so it follows on its own.
- The speaker's puppet is not drawn on the listener's screen while the camera stands at its
  eye (`ListenCamera.last`, held while the zoom eases out and empty without a zoom; nvforever
  `coop::scene::hide_speaker_while_listening`). It is drawn again when listening ends
  [design]. Without this, co-op runs on 2026-12-01 showed the speaker's torso, its head cut by
  the near plane, across the left of the listener's view [observed].

While listening, the HUD and the crosshair are hidden (`hud.rs`, `reticle.rs`), the player
is held still, and the mouse and attacks are taken (`PlayerControl::wheel`). World
activation is off (`coop_listen::holds_input`).

## 6. Votes and heads

`ChoiceRow::votes` (`dialogue_menu.rs`). Votes are drawn beside the box, to its right and level
with their row, on the band's shade: the plain Vault Boy head (the same picture for every
voter), as high as a row of one line, and the name after it in font 3 (`vote_spots`). There
they never cover the choice's words, and a vote moves nothing in the list. Several voters
stand side by side; if their names do not fit, only the heads are drawn. On a screen with no
room beside the box (4:3) and in the touch layout, the heads stand at the row's right end.

Where the speaker has "[Tab] Goodbye", a listener has the menu key and "Leave" (the same
setting hides it).

Every screen showing the list shows the heads: the speaker's, and every listener's own
copy. Only the speaker's choice is made. The listener's cursor is its own and is never sent.

## 7. Shared skills (`fnv_game::coop_listen`)

- `Game::coop_listen_boost` holds, for each skill and S.P.E.C.I.A.L. attribute, the highest
  value among the listeners (`combine`). The engine sets it each frame while this player
  talks, and leaves it empty otherwise.
- Applied only to a dialogue line's own conditions (`line_verdict`, wrapped in
  `with_listen_boost`) and to the tag numbers (`challenge_levels`). Only GetActorValue,
  GetBaseActorValue and GetPermanentActorValue on the player are touched, each read as
  `max(own, boost)`. The Fallout 3 style speech chance uses the boosted Speech and Charisma.
- When the boost changes, the offered list is rebuilt (`Game::refresh_listen_choices`, from
  the line that offered it; a guest in Party mode asks the host for it, §1). A check that now passes shows its pass line and its plain
  `[Speech 50]` tag; one that now fails shows its fail line and its red frame.
- [design] If the last choice disappears, the local conversation ends. For a Party guest,
  the host returns the remaining services or ends the talk without running a local follow-up.
- Nothing else reads the boost. Result scripts, perks, XP, rewards and quest stages go to
  the speaker exactly as they would alone.

## 8. Open

- The look of the heads (size, where on the row, font 3 for the name) is NVForever's own;
  the original has nothing like it. Every voter shows the same plain Vault Boy head.
- The NPC's spoken line reaches the listener through the existing remote speech (within
  hearing range). The menu shows the text wherever the listener stands.
- Script-edited prompts (`TopicInfoSetPrompt`) are read from the listener's own data, so
  in the listener's menu a mod's run-time prompt change shows the unedited text.
- Setting: the Lobby menu's Social tab, "Listeners' skills count in conversations"
  (`listen-skills`, on by default, kept in `coop-lobby.ini`). It is the host's rule for the
  whole lobby: it reaches the guests with the host's other rows, and a guest's menu shows it
  read-only ("Set by the host."). With it off the host counts no values a guest sends.
