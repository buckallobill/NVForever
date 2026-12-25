# Co-op shared progress (design)

How a co-op session's story progress, experience and rewards reach the players, and what
each player's own save keeps from it. NVForever's own design: the original has one player
[design]. It builds on the save groundwork in `coop-save.md` and on the world sync. Single
player is unchanged: nothing here runs without a co-op lobby (`Game::coop_game`,
`coop_session`, the `Role::Solo` checks).

Code: `fnv_game::coop` (the host's story as a guest reads it, story gate, checkpoints),
`coop_joint` (stage claims), `coop_prereqs`, `coop_rewards`, `coop_uniques`, `coop_kills`,
`coop_perks`, `coop_story`, `coop_services`, `story_guards`; the engine side is
`nvf_play::coop_progress`, `nvf_coop::story` and nvforever `coop/story.rs`.

## 1. Terms

- **Host world**: what lives only in the host's game and save (the world, quests, globals).
- **Character**: what travels with a player and lands in its own save (`coop::Character`).
- **Own world**: a guest's own game as its save had it when it joined. While the guest is in
  the host's world it does not run; its save keeps it (`nvf_play::save::KeepSolo`).

## 2. What is shared and what is each player's

| Part | Rule |
|---|---|
| Base-game main story | Host world. Claimable like a side quest; a guest that wants it host only sits out its questlines (`coop-quest-sync.md` §2). |
| Side quests, every DLC quest | Host world. With joint progression on, a guest that qualifies claims each stage the host sets (§3). |
| World state | Host world. |
| What picking an item up does to a quest (a note, a count, a stage) | Host world, whoever takes the item (§6.1). |
| XP and level | Character: quest XP, script XP and a share of kill XP (§4.2). |
| Perks, skills, S.P.E.C.I.A.L. | Character. Perks the host's story gives a guest are taken back when it leaves, unless they are a unique reward of a claimed stage (§4.1). |
| Karma | Character: a kill moves the killer's karma. |
| Reputation | The host's applies in the host's world. A guest's own changes through the stages it claims and through its own acts inside those quests (§3.6). With the host's lobby row "Shared faction standing" on, a guest's talk and Pip-Boy read the host's reputations and each player's own disguises count (`fnv_game::coop_standing`); the guest's own save keeps its own. |
| Caps, inventory | Character. Unique rewards go only to claimers (§4.1); other story items are taken back when it leaves, hand-outs included unless the character claimed the stage that handed them out (§4.1). |
| Map markers found | Host world, and also written into the guest's own save. |
| Challenges, achievements | Each player's own acts only; a claimed stage gives no achievement. |
| Clock, weather | Host world. |

## 3. Joint progression, per stage

### 3.1 The rules

A guest is asked once per join whether to share quest progress (the join question). A guest
claims a stage the host sets when all of these hold:

1. it said yes (its Quest Sync is on, `coop-quest-sync.md` §1);
2. it does not sit out a questline the quest belongs to (`coop-quest-sync.md` §2-3), and
   the quest is not one of each player's own (`coop_joint::PER_PLAYER`);
3. it is connected when the host sets the stage;
4. the quest's prerequisites hold in its own world (§3.3);
5. continuity: it has every earlier stage of the host's path, claimed or done in its own world.

Joining late fills in nothing already set.

### 3.2 Identity and presence

- A character has a stable random ID (`coop_joint::CharacterId`), made the first time it
  joins another player's game and sent with its join choice (`Progress::JointChoice`); a
  solo save never carries one. A slot number never names a character across sessions.
- The host's save keeps which characters were connected for each stage it set
  (`coop_joint::SessionPresence`, an optional field of the save, absent in a solo save). A
  guest that left and came back resumes claiming from it.
- The quest record has no main-story flag [observed: `schemas/fnv/gameplay.json` QUST], so the
  base-game main story is told by editor ID (`coop_joint::MAIN_STORY`, kept for the logs
  and tools) and its questlines by roots (`coop_questlines::LINES`).

### 3.3 Prerequisites, from the data

A side quest starts from a dialogue line or a script. A second way in is another quest's stage whose
result script starts it; that way asks the other quest's stage (`coop_prereqs`). A stage the character
claimed with the host counts as done for these checks, since its own world replays it first (§3.5). The conditions on the line or the script
branch that starts it are the original's own prerequisites; `coop_prereqs` reads them from the
load order at first use, and `fnvtool coop prereqs` prints them for review. They are checked
against the guest's own world at its first claimed stage of a quest.

### 3.4 Missed stages

| Case | Result |
|---|---|
| Not connected for stage N, or sharing off | N is missed; continuity breaks for the later stages of that path unless the own world already did N. |
| Prerequisites fail at the first stage | Nothing of that quest is claimed this time. |
| A unique reward's own condition fails | The stage is claimed, the reward is not. |
| Own world already past the stage | Nothing is written; continuity holds. |
| Own world ended the quest | Nothing more of it is claimed. |

A stopped claim leaves the own world at the last claimed stage, which is a state the original
can be in, so the guest can go on solo from there.

### 3.5 Claims into the own world

Each claimed stage goes at once into the character's claim ledger
(`coop_joint::ClaimLedger`), so it is in the guest's save. When the character's own world next
loads (solo or hosting), `Game::replay_claims` applies the ledger before the first frame: each
stage in order, through the dialogue line that set it on the host when one did (its result
script carries choices no stage records), else `SetStage`, so the stages' own scripts make the
world match (the engine runs it on the played world, `script::with_world`). A challenge the replay completes (a replayed quest counts as completed) runs
its reward script muted too, so it pays no XP [design, #8804]. A replayed quest with a GameMode
script is held until that script's first run after the replay, and this run is muted too, because
it is the one that would react to the replayed stages; the hold is saved with the game and ends
when the quest stops or is reset (`Game::coop_replay_hold`) [design, #8804]. Rewards given live are muted while it runs (`Game::coop_replaying`): RewardXP,
items and caps to the player (AddItem, AddItemHealthPercent), AddAchievement, ShowMessage, StartConversation. A SayTo says
nothing, but the line the speaker would say (chosen as a SayTo chooses it, its conditions read
in the guest's world) has its result scripts run at once, and so on through the SayTos they make,
at most `coop_joint::REPLAY_SAY_DEPTH` deep. That is how a companion a stage hands over is hired
in the guest's world: the King's line sets Nothin' But a Hound Dog's stage 10 and SayTos Rex,
and the line said then marks Rex available and has him SayTo the player the followers' hire
topic, whose line for Rex hires him [observed: FalloutNV.esm INFO result scripts and
conditions, `fnvtool script decode` and `dialogue lines`]. No list of lines is kept. One
line per quest shows ("From co-op: <quest>"). The stages replay in the order they were claimed across quests (`ClaimLedger::order`), so a quest another
quest's stage starts is replayed after that stage [design]. A ledger is never applied in another host's world.

### 3.6 Reputation and karma inside claimed quests

Stage scripts' reputation changes reach the own world through the replay. A guest's own acts
inside a quest it has an open claim on (a seen murder's infamy) are kept as a reputation change
in the ledger and replayed with the stages. Karma moves for the killer at the kill.

## 4. Rewards

### 4.1 Always and unique, from the data

- **Always** (every connected player): quest XP, script XP, caps, and items that are not unique.
- **Unique**: an item, perk or spell that only the quest's own scripts give and no other source
  in the load order provides (no leveled list, placed reference, container, inventory, other
  script or recipe). `coop_uniques` computes it from the load order at first use, so add-ons
  and mods are covered; `fnvtool coop uniques` prints it. A unique goes live only to guests that
  claimed the stage that gives it.

A hand-out the host's quests gave (an item, a note, a Caravan card) is live for the guest in the
host's world, and recorded with the quest and stage that gave it (`coop_story::HandOut`). When the guest leaves,
its own save keeps it only if the character claimed that stage (waiting in the ledger or replayed);
otherwise it is taken back with the rest of the host's story, so the own save never holds the item of a
stage its own story has not reached. XP and caps are not hand-outs: they stay (experience is never
lost on leaving) [design].

**Early reward timing (#8652)** [design]: the host's `RewardLedger` holds a completion's
reliable `Progress::Reward` for `AFTER` (60) frames so late-paying quest scripts are included.
To avoid a 1.2–1.4 s delay on guests, the host also sends the XP and caps already known at
completion immediately on the optional kind-32 extension lane (`features/reward-early.wire`,
feature `8652` revision `2`, optional; host-only `RewardEarly { quest, award, xp, caps }`,
20-byte little-endian body (`award` is 64-bit), sent in three copies only to guests that negotiated `8652`).

Each completion has an `award` number, the same in the early part, the full reliable
`Progress::Reward` and a returning player's catch-up; a quest completed again has a new one, and
so has each script XP award. Each run of a host starts its numbers at a random 64-bit one, so two
hosts, or two runs of one, do not give the same number. The guest keeps what it was paid per
award (`CoopAwards`): the early part pays once, the full amount pays the rest once, and nothing
of the award is paid after that, in whatever order they come. The guest's copy of the host's
quest stages takes no part in it: story pages travel apart from rewards, so the stage held when
a reward comes may be an earlier or a later completion's. The fraction of an XP point the early
part drops after the guest's perks is added to the rest.

`CoopAwards` is saved with the character, as its XP and caps are, so a guest that loads a save
is paid what that save lacks and no more. It keeps every award whose full amount has not come,
and the last 4096 that were paid in full.

The award number goes on the reliable stream (`Progress::Reward` tag 13) only to guests with
`8652` revision `2`. Any other guest joins as before and gets the plain reward (tag 0) once the
window closes, deduplicated by quest, stage and amount (script XP is not).

**Immediate script XP (#8656)** [design]: XP that the host's scripts give outside an open
quest completion (loose gains outside any result script, and gains held for a paying quest's
result script) is paid to guests at once via today's reliable quest-0 `Progress::Reward`
(`SCRIPT_XP`, `caps: 0`), each with its own award number, so script XP heard live and again in
a catch-up pays once and two awards of the same amount both pay. The host's `RewardLedger`
records how much XP was already sent per `recent` / `held` gain so that when a later completion
claims those gains its `early()` and `due()` amounts exclude the already-sent XP (totals stay
equal: sent early + completion remainder = host gain) and expired unclaimed loose gains are
never sent twice. Caps still wait for a completion (a script's caps may be a sale). With Quest
Sync off a guest still takes quest completion rewards and quest-0 `SCRIPT_XP`
(`coop-quest-sync.md` §3, with #8636), so sending at once does not mis-route for it. A sharing
guest that sits out a questline refuses that line's quests but takes quest-0 `SCRIPT_XP`: while
one is present, or away with a catch-up to come, the host turns `RewardLedger::send_loose_now`
off in `coop_progress::rewards` to keep the `BEFORE` / `WAIT` hold windows, so a sat-out quest's
XP is not mis-routed as `SCRIPT_XP`.

### 4.2 Kill credit

The killer keeps the kill's whole XP, as for the player's own kill in the original. Each other
player in the fight (the target fought it, or it hit the target within the share window, or its
hit began the fight the target is still in) gets a share. Karma and the kill count go to the
killer; damage and hit challenges count each player's own hits [design; the share and the window are numbers to tune in play].

## 5. Saving, leaving, coming back

| Case | What happens |
|---|---|
| A guest leaves (the lobby screen's Leave, or the main menu), or the host ends the lobby | The guest's own game is saved with its character as it is now (experience, level, perks and what it carries; the autosave is not held up by an open menu or conversation); Leave then loads that save, so the guest is back in its own game; the host's story grants are taken back except the uniques of claimed stages. The ledger and found markers are in that save. |
| The same guest rejoins | It is asked again; the host's presence record says which stages it was there for. |
| A guest joins another host | Only the character carries over; the ledger waits. |
| A guest plays solo later | Its own world loads and the ledger replays (§3.5). |
| The host saves its game | With shared progression on, the save also keeps where each guest's character was (§5.1). |
| The same character joins a session started from that save | It spawns at that place instead of beside the host (§5.1). |

A guest's save never makes the host write a save of its own (`Progress::Save`, host checks in
`nvf_coop::guard`).

### 5.1 A guest's place [design]

With a guest's shared progression on, the host's save keeps where that guest's character was
(`coop_joint::SavedPlaces`, an optional field of the save like the presence record, absent in
a solo save and in a save of a host that never had such a guest): a worldspace or an interior
cell, the feet and the heading, by the character's ID (§3.2).

- **Who writes it.** The host, from the place it sees on that guest's own connection
  (`nvforever` `coop/places.rs`). A guest sends no place. The only thing it names is its
  character, in the join choice, which the host already holds to one character per
  connection. A character that another heard connection holds is answered with
  "no place" and not followed.
- **What is kept.** A place whose cell (an interior cell, for an interior place) or worldspace is a record of the host's load order
  and whose numbers are finite and within `SavedPlace::LIMIT`; nothing else. Recording starts
  once the guest has arrived where the host sent it (within 1500 units of its saved place, or
  of the host when it had none), or 30 s after the join choice, so the place a guest's own
  save left it at is never kept. At most 64 characters are kept.
- **The answer.** To each join choice that shares progress, the host answers that guest
  alone (`Progress::Spawn`, required feature 5942 revision 1): its saved place if it still exists in the
  load order, else "none".
- **The guest.** The joining trip (`rejoin.rs`) waits up to 5 s for the answer when the guest
  shares progress, then goes to the saved place; with no place, no answer, sharing off, or
  after everyone was down (the party goes back beside the host), it goes beside the host as
  before. A guest already within 1000 units of its saved place stays.
  Only the first trip into a lobby can use the saved place, and later trips in the same
  session go beside the host, including after the host loads a save.
- **Edge cases.**

| Case | Result |
|---|---|
| The saved cell or worldspace is not in the load order | Beside the host; the old place is replaced by the next real one. |
| The character is new to this host's save | Beside the host; kept from when it has arrived. |
| Saved inside an interior the host is not in | It spawns in that interior; guests roam on their own. |
| Shared progression off | Nothing is answered or kept; beside the host, as today. |
| A guest names a character another connection holds | No place given, none kept. |

Single player is unchanged.

## 6. Story guards and the story gate

- **Story gate.** A host's talk with a story NPC waits until every other player is near it
  (`Game::story_gate`, `STORY_NEAR`); a script's own StartConversation is not held.
- **Story locks.** Only a story script's DisablePlayerControls (a quest's script or stage, a
  dialogue result, a trigger volume's script) holds the guests (`Game::story_locks`).
- **A script's move of the host (`[design]`).** When a script moves the host's player
  (`MoveTo`), the guests within `STORY_NEAR` of where it stood are summoned to the new spot
  (one loading screen; the same spot again within 2 s is one trip). A guest farther off goes
  too only if it was in the host's own place (the same worldspace or interior cell) and the
  nav search finds no walkable way to the new spot (#5364: a bunker whose only door needs a
  key); one in another worldspace or cell stays where it is (#6112: the Lucky 38 elevators
  move the host to the penthouse behind locked doors). A guest in the host's cell far from
  the host is still pulled. A guest summoned within the last 15 s counts as at the summon's
  place while it loads. Single player has no guests and is unchanged.
- **Story guards.** NVForever's fallbacks for scenes seen to stall with several players
  (`crate::story_guards`); they run only in a co-op game. At each step the log says
  what the scene's actors do and what could hold their greeting (`Game::greeting_state`,
  #9673): the story gate above holds one with no limit, also while the scene has the host's
  controls.

### 6.1 Items whose pickup moves the story [design]

Some items move a quest when a player gets them: the item's own script adds a note, adds one to a
quest's count, or sets a stage or an objective. When a guest takes such an item, the host's quest
moves too, once for each item of the host's world, whoever takes it (issue #6105).

- **Why.** The script runs in the game of the player who got the item. For a guest that changed only
  the guest's copy of the quest, and the host's story pages put it back. The Hidden Valley patrol
  holotapes (0x0015D9D9, 0x0015D9D8, 0x0015D9DB) are such items: they lie on three dead bodies, not
  loose in the world [observed: FalloutNV.esm, the CNTO entries of NPC_ 0x0015A7B8, 0x0015A7B5 and
  0x0015A7B4 (`fnvtool esm decode`), and no placed reference of the three items (`fnvtool world
  refs`)]. So the rule covers items on bodies and in containers as well as loose ones. What these and
  the other items' scripts do is in `docs/spec-notes/story-item-pickups.md`.
- **Which items.** Read from the script, never from a list: an `OnAdd` block that writes a quest's
  variable or calls one of `coop_story_items::STORY_CALLS`. A script that uses the script extender's
  own statements in that block is left alone, because its parts cannot be told apart.
- **A script that does both.** The host runs only the world's part when a guest takes the item: the
  story calls, writes to other scripts' variables and to globals, map markers, and calls on a named
  thing other than the player (someone who appears because the item was found). What it does to the
  player who took it (items, perks, messages, achievements) stays with the guest. When the host later
  takes its own copy, only that second part runs. A stage the script sets runs in full. A call on a
  named thing that has the player among its arguments (start combat with, move to or greet the player)
  is the second part's too, except `KillActor`, where the player is only the killer.
- **A script that guards itself.** Some scripts note in a variable of their own that they ran. The host
  keeps that variable for the world's part, starting from its own player's, so two placed copies count
  once whoever takes them, as they do for one player. The host's player still gets its own part. A script that also
  removes its own item (the weapon schematics) starts afresh with the next copy, as for one player,
  so each further copy improves the note whoever takes it.
- **Once.** The host keeps how many of its own copy of the item were counted for guests, by where the
  item lay. A second guest's copy, a guest that comes back and takes its copy again, and a copy the
  host took first count nothing. The count is in the host's save (`coop-save.md` §5).
- **What a guest drops or puts into a shared container** is known to the story only for as many as
  guests took and the host counted. When the host picks up more than that (an item the guest bought or
  brought along), the script runs in full, as for any item new to the host.
- **Who keeps the item** is as before, with Shared loot on or off. With it on, the host counts the
  takes it grants. With it off, the guest tells the host only about such items, and the host's copy
  stays where it is. The guest remembers the last 32 such takes it told the host of
  (`OWN_TAKES_MAX` in nvforever `coop/loot.rs`) [design: more than are ever under way at once].
- **The host decides.** It checks that the item is there in its own world and that the guest is in
  reach, as for any take. A guest names a reference and, for a container, an item. It never names a
  script, a quest or a variable.
- **On the wire** nothing is new: `Loose::Took` for a loose item, `Loot::Request` for a container or
  a body. A host of an older build ignores the second and answers the first with a refusal of
  nothing, so the guest keeps its item and the quest does not move, as before.
- **Not covered.** A condition in the script that asks about the player asks the host's player. An
  item the host put back into the same container can count again. An item that never lay in the host's
  world (bought, pickpocketed, given by a script) is not told to the host. If a container's reset takes
  such items away, the host's next pickup of one can miss the story part. A script that waits inside
  its `OnAdd` block (mods only) does not go on after the wait. A script that uses one function both as
  a statement and inside an expression gets no answer in the part that leaves it out. If shared loot is
  switched on while a guest's take is on its way, the guest keeps the item and a take from a container
  is not counted. When the host takes a copy that was counted already, its part of the script sees the
  story as moved, so a message can be the one for a further copy. If the world's part gives the host's
  player the same item again, the two runs share the script's variables. A `KillActor` in the script
  counts as the host player's kill.
- **A save that is already stuck** is not repaired: the host's game cannot know what a guest took
  before. For the Hidden Valley patrols the host can enter `SetStage VMS55 30` in the console.

## The world's pause (`[design]`)
- The shared world pauses only when every player in play is in a menu at once; one player in a menu never stops it for the others. Single player is unchanged.
- Which menus count: the pause menu, the Pip-Boy, other full menus and a conversation. The console's free camera and a photo view are not menus (they do not hold the world).
- A player who is lost (no packets for a while) does not count as in play, so a dropped connection cannot keep the world running or hold it paused.
- The symbol: two bars at the top left, shown while the whole world is paused.
- The in-menu state travels as `more_flag::IN_MENU` in a player's state (protocol version 156); an older build refuses the join.

## A script's own death of the player (`[design]`, #6601)

- In the original, a player's death is a reload, so a script that kills the player and then tears down its own state (stops its quest, zeroes its counters) never lives on in that state. In co-op the player comes back in the same game, by a revive or a respawn, and the script's work after the kill would stay done: the quest stopped for good.
- **Rule [design]:** when a script of a quest, reference or item runs `KillActor` on the player in a co-op game, the game keeps what that script owns as it stood just before the kill: its quest's state (running, stages, objectives, delay) and its script's variables. When the player is brought back, by a revive or a respawn alike, what the script did to it after the kill is undone (`fnv_game::resurrect`, `Game::resurrect_coop_player`). The restore comes before the resurrection and is given once; a death no script caused keeps nothing. Only the killing script's own quest and variables are put back: other quests, the world and the other players are not rolled back.
- **Rule [design]: what others did while the player was down stays.** The world and the other players go on in that time. The game keeps a second copy of the same state when the run that killed is over, and the revive undoes only what that run changed: a stage, objective, flag or variable that differs from the second copy was changed later and stays as it is now. This is decided for each stage, objective flag and variable on its own.
  - A variable the script and someone else both changed keeps the later value. One that was only counted up or down (`set n to n - 1`) keeps that step, counted from the value before the kill: a count of 1 that the script zeroed and another script then lowered comes back as 0, not as 1 or -1.
  - The run counts with everything it called, all its blocks of the event, and what follows its ScriptWait. A run still in its ScriptWait at the revive does not go on. The later runs of the killing script's own per-frame blocks (GameMode, MenuMode, ScriptEffectUpdate) while the player is down count as its work too: a script may tear down a frame after the kill, or in every frame. What others changed between two of its runs is taken in before each run and stays, also when the script writes over it. Its event blocks (someone leaves a trigger, activates something) are caused by others: what they do stays.
  - A stop of the quest that the script had already stopped, or a stage it had already set, changes nothing and cannot be told apart: it is undone with the script's own.
  - Limits of the step rule: only `set n to n + x` and `set n to n - x` count as a step. Other spellings (`1 + n`, `let n -= 1`, a longer expression) keep the later value as it is. A step followed by a clamp (`if n < 0`, then `set n to 0`) keeps the clamped value. A step the other script skips by its own guard, because the killing script had zeroed the count, never happens, so the count comes back without it.
  - A stage the killing script itself sets in a per-frame block while the player is down, because of what another player did, is undone too; the script sets it again after the hold if its condition still holds, and the stage's result runs again. A kill from a stage's result has no script instance, so later runs of that quest's script count as others' work.
  - Only the quest's state and the script's variables are undone. Items, notes and XP a stage gave after the kill stay given, and a message a guest already saw is not taken back; the host's quest state goes to the guests as it is after the revive.
- General: no quest or add-on is named. It covers any quest, object or item script of any plugin that ends the player and then clears up after itself.
- **Why not "a scripted death is not revivable" [design]:** the respawn path would need the same restore to bring the quest back, so doing the restore once covers both ways back, and a down stays a down for every cause (no change to who may revive whom, no wire change).
- **The kill condition comes back with the state.** The state just before the kill is the state in which the script decided to kill. When that condition lives in the script's own variables (a countdown that ran out, a flag), giving the state back gives the condition back, and a player revived where it fell would be killed again in the script's next run: a death loop. A reload from before the condition held would give the player time to get away.
- **Rule [design]: the killing script is held.** After the player is brought back, the per-frame blocks (GameMode, MenuMode, ScriptEffectUpdate) of the script instance that ran the kill do not run for 10 s of game time (`fnv_game::resurrect::SCRIPTED_DEATH_HOLD`). Its event blocks and every other script run on, so what other scripts write to its variables in that time (the player left an area, a count went down) is there when it runs again. Then it runs on from the state before the kill: a condition that has cleared stays cleared and the script's own reset takes over; a condition that still holds kills again, as it would kill a player who stayed there after a reload. A kill from a quest stage's result script holds no instance: it has no instance of its own. The completed stage stays recorded.
- **Why not restore less, or state from an earlier point [design]:** what drives the kill cannot be told from the rest of a script's variables in general, and variables other scripts keep in step with the world (how many areas the player stands in) must stay as they were at the kill, or they no longer match where the revived player stands. A hold needs no knowledge of the script.
- **Why 10 s [design]:** the original gives no number (it has no revive). It is long enough to walk out of a room and short enough that a script meant to end the player is not switched off.
- **Lifetime [design]:** the death record belongs to the successful local player's kill. A nested attempt refused during a pre-death callback leaves the accepted kill's record intact. Only co-op revive or respawn restores the record. Other resurrection paths discard it. The restored instance starts with a fresh script clock, and a second revive can hold a second instance without ending the first instance's hold. Leaving a lobby or starting or loading a game discards the transient records and holds. Single player is unchanged.
