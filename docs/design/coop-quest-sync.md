# Co-op: a guest's quest progression sync, and questlines to sit out

[design] A co-op guest chooses whether the host's quest progress also counts in its own
save, and can sit out whole questlines: for example, share the main story up to Benny and
the Platinum Chip, then keep Mr. House's quests out of its own save. Turning sharing off,
or sitting a line out, while a shared quest is part way through warns first. It builds on
joint progression (`docs/design/coop-shared-progress.md` §3).

Code: `crates/fnv-game/src/coop_questlines.rs` (the lines, the guest's choices, the checks),
`coop_joint.rs` (the host's offers), `engine/nvf-play/src/coop_progress.rs` (the guest's
filter, the choices sent to the host), `engine/nvf-play/src/lobby.rs` (the menus),
`engine/nvf-coop/src/progress.rs` (`Progress::JointChoice` carries the lines sat out),
`engine/nvforever/src/coop.rs` (the lobby's player list).

## 1. What the guest chooses

- **Quest Sync** (On/Off), in the guest's Co-op screen (pause menu › Co-op). It is the
  join question's answer (`coop_progress::CoopProgress::joint_ask`) kept: once a character
  has answered either way, the question is not asked again and the toggle changes it at
  any time, also mid-session.
- **The question [design, #10222]** is a message box like the game's own (Not now, Yes, No), so
  the keyboard, the mouse and the controller work it. It opens once the guest stands in the
  host's world: the syncing screen is down, no menu, conversation or other box is up, the
  lobby screen it joined from is closed, and the guest is not down. An answer is kept as the toggle's is. "Not now", which is framed when
  the box opens and is what a box closed from outside answers, decides nothing: the question
  is asked again at the next join. A load that restarts the guest's game is a new join.
  `NVF_COOP_JOINT` (test runs) answers without the box.
- **While the question is open** nothing is shared, and the host already has the guest's
  character: `Progress::JointChoice` goes with sharing off, then again with the answer when that is
  yes. So what needs only the character (companions in Party mode) does not
  wait for the answer, and the host's player list says "not sharing quests" meanwhile. No wire
  change.
- **Per host [design].** A guest that joined by online code has the host's proven key
  (the one the matchmaking service gave and the host answered with). The choice made with
  that host is kept under that key (`QuestSync::by_host`, hex, at most 64 hosts), and
  joining the same host again restores it without the question; the toggle changes it.
  A host not seen before is asked as above. A join by address has no proven key, so nothing
  is remembered. On joining, a corner line says whether sync is on with this host, and
  whether that was kept from the last visit. No wire change.
- **Questlines**, a sub-menu of the same screen: every line in §2, each "Synced" or
  "Sitting out". The sub-menu stays usable while sync is off (the choices wait for it).
- Both are saved **with the character** (`PlayerState::quest_sync`, carried by
  `coop::Character` like the claim ledger), so they hold across sessions, saves and hosts.
  Lines are saved by key (`"house"`), not by position, so a later table keeps old saves.

## 2. Questlines: how they are grouped and where they split

A line is a short list of **roots**, its split points (editor IDs [observed:
FalloutNV.esm and the DLC masters' QUST records, `fnvtool esm inventory`]), or a DLC
plugin. Everything else comes from the data (`coop_questlines::compute`):

1. **Roots** by editor ID.
2. **Families**: a quest whose editor ID is a root's plus a suffix (the timers, the
   support and fail quests: `VMQHouse` → `VMQHouse1`…`VMQHouse8`, `VMQHouseFail`,
   `VMQHouseLockdown`; `VMS46` → `VMS46Timer`). Where the root ends in a digit the suffix
   may not start with one (`VMS2` must not take `VMS20`). A quest named as another line's
   root is that line's, not a family member (`VMS29a`, Birds of a Feather, is Cass's).
3. **DLC plugins**: every quest of the line's master (`DeadMoney.esm` …).
4. **What they start**: a quest started (`StartQuest`, or `SetStage` to its first stage)
   by a member's quest script, stage result scripts or dialogue lines joins the line,
   to a fixed point. It never takes a quest that is a root, family or plugin member of
   another line, nor a quest that runs from the game's start (start-game enabled: the
   dialogue holders and timers every line touches).

A quest can belong to several lines (it is a root of each). It is **sat out when any of
its lines is**: the guest's own save never takes a stage it chose to keep out of.

The data's prerequisite reading (`coop_prereqs`) links only one base-game quest (VMS51 to
VMS05) [observed: `fnvtool coop prereqs` over the six masters], so it cannot group lines:
hence roots plus the start graph. `fnvtool coop questlines` prints the table for review.

| Line (key) | Roots, the split points | Notes |
|---|---|---|
| Main story: to Benny and the chip (`main`) | VCG02, VCG03, VMQ01, VMQTops | Back in the Saddle, By a Campfire on the Trail, They Went That-a-Way, Ring-a-Ding-Ding! The trunk every branch shares. |
| Mr. House (`house`) | VMQHouse (+family), vfreeformlucky38 | The House Always Wins (all eight and Lockdown/Fail), The Moon Comes Over the Tower. |
| NCR (`ncr`) | VMQ03a, VMQ05, VMQNCRFail, VHDKimballSpeech, VHDAssassinationDialog | You'll Know It When It Happens, For the Republic Part 2. |
| Caesar's Legion (`legion`) | VMQ02, VMQ03b, VMS35, VMQCaesarFail | Render Unto Caesar, Arizona Killer, Et Tumor, Brute? |
| Yes Man / Independent (`yes-man`) | VMQYesMan01 (+01a), 02, 03, Failsafe, Support | Wild Card. |
| (the four above) | vHDBattleController, VHDHouseBattle, VHDLegionBattle, VHDIndependentBattle, VMQ06, VMQEndStates (+family), VLegateShowdown | The Battle of Hoover Dam and the ending: listed under the branch it ends (VHDHouseBattle: House …) and the shared ones (Eureka!, Viva Las Vegas!, end states, the Legate) under all four, so they sync only when no branch is sat out. |
| Dead Money, Honest Hearts, Old World Blues, Lonesome Road, Gun Runners' Arsenal | their master | All of each DLC, main line included. OWB's implant quest stays each player's own (`coop_joint::PER_PLAYER`). |
| Brotherhood of Steel (`bos`) | VMS55 (+a, b) | Still in the Dark, Tend to Your Business, Eyesight to the Blind. |
| Boomers (`boomers`) | VMS23, VMS15, VNellisJack, VNellisInfestation, NellisSunshineBoogie | Things That Go Boom, Volare!, Young Hearts, Ant Misbehavin', Sunshine Boogie. |
| Great Khans (`khans`) | VMS45, VMS46 | Oh My Papa, Aba Daba Honeymoon. |
| The Kings (`kings`) | VMS19, VMS29 | G.I. Blues, Kings' Gambit. |
| Omertas (`omertas`) | VMS21 (+a) | How Little We Know, Bye Bye Love. |
| White Glove Society (`white-glove`) | VMS18 | Beyond the Beef. |
| Powder Gangers (`powder-gangers`) | VMS02 | I Fought the Law. |
| Goodsprings (`goodsprings`) | VMS16 (+b) | Ghost Town Gunfight, Run Goodsprings Run. |
| Companions: Boone, Cass, Arcade, Veronica, Rex, ED-E | VMS53, VCassCompanion + VMS29a, VMS54, VMS49, VMS24, vDialogueEDE | One for My Baby, Heartache by the Number and Birds of a Feather, For Auld Lang Syne, I Could Make You Care, Nothin' But a Hound Dog, ED-E My Love. |

The names and editor IDs are [observed] (the masters' FULL and EDID). Which quest belongs to
which faction or companion is [hypothesis], to check
with `fnvtool coop questlines`; editing a row of `coop_questlines::LINES` is the whole change.
Raul and Lily have no quest record of their own named in the masters (their quests live in
`VDialogueRaul` / `vDialogueLily`, dialogue holders), so they have no line yet. Quests in
no line follow the main toggle only.

**An example.** Main story synced, Mr. House sat out: Ring-a-Ding-Ding! (Benny,
the Platinum Chip) is `main` and keeps syncing; the first House quest is a `house` root, so
from The Moon Comes Over the Tower / The House Always Wins, I on nothing is taken.

**The base-game main story is shareable.** Joint progression alone keeps it host only
(`coop_joint::MAIN_STORY`). With the questlines it is offered like any other quest, so two
players can play the main story together and keep the same decisions in their own saves;
a guest that wants it host only sits out `main` and the four branches.

## 3. What a sat-out line (or sync off) means

For a quest whose lines are sat out (while sync is on), or every quest while sync is off,
the guest:

- claims no stage (the host leaves it out of the offer, and the guest turns down any that
  still comes: `StageResult` not taken), so its own save keeps its own stage and objectives,
  and takes no hand-outs (`Progress::Gift`, including plain hand-outs that name no quest
  when sync is off);
- with **sync off**, still takes the host's quest completion XP, caps, loose script XP
  (`Progress::Reward`), and the "Quest completed" line (`Progress::QuestEnded`, completed
  only — not "Quest failed"), each exactly once when the host gets them (`Game::coop_takes_quest_reward`);
  for a **sat-out line** (sync on), takes none of it (no quest XP, caps, hand-outs, or
  "Quest completed / failed" line);
- keeps the quest in its Pip-Boy list as the host's world shows it (it plays that world);
  a quest of a sat-out line (sync on) has "Sitting out: not shared with your own save"
  under its objectives instead of the shared line.

**Change from before:** turning sync off keeps the guest's own save free of the host's
stages, objectives and hand-outs while still giving the guest the host's quest completion
XP, caps, loose script XP and "Quest completed" line, each exactly once as the host gets
them. Sitting a line out while sync is on still skips all of it (stages, hand-outs, XP,
caps and completed/failed lines). Kill XP and hit credit are not quest progress and still
come.

Stages already claimed before the choice stay in the ledger and replay at the next load
of the guest's own save: they happened while it shared.

## 4. The warning

Turning sync off, or sitting out a line, while one of the guest's shared quests is part
way through opens a confirm box. "Part way" ([`coop_questlines::in_progress`]): the
character's ledger has a claimed stage of the quest (waiting or replayed), and the quest
is not completed or failed in its own game nor ended in the host's. The box names those
quests (in the line, for a line) and says they stay at their current stage in the guest's
own save and stop following the host; turning sync back on later only picks a quest up
again if no stage was missed (`coop_joint::check` continuity). Confirm or Cancel.

## 5. What the host sees

`Progress::JointChoice` carries the lines sat out (a bit per row of `LINES`; all players run
the same build). It is sent at join and again whenever the guest changes either choice.
The host's lobby list shows each guest's state: "(sharing quests)", "(sharing quests,
sitting out Mr. House, NCR +2)" (two by name, so six players fit the screen), or "(not
sharing quests)". The host's offers skip a guest for a
quest it sits out, and no presence is recorded for it.

## 6. Shared world state: what the guest sees

The host is authoritative over the world the guest plays in, so a sat-out line does not
change what the guest sees there:

- **In the host's world** the guest sees the host's choices as they are: NPCs the host's
  path killed are dead, factions are as hostile or friendly as the host's world has them,
  dialogue follows the host's quest stages. A guest that sat out House still meets a
  Lucky 38 that is open to the host. Nothing hides or alters this: there is one world.
- **In the guest's own save** nothing of a sat-out line arrives: no stages, so no stage
  scripts run on replay (the scripts are what kill, move, or set factions in the original:
  `SetStage` results), no rewards. Its NPCs are alive and its factions as the guest left
  them. Reputation already follows this (`coop_joint` §3.6): the host's reputation stays in
  the host's world, and the guest's own acts' reputation is kept for its own save only while
  a claimed quest is open, which a sat-out quest never is.
- **The guest's own acts in a sat-out quest** (it kills an NPC the host's quest wants dead):
  the kill happens in the host's world (world state), XP from the kill comes as kill credit,
  and its own save does not get the stage that kill sets. [design: the most reasonable
  reading of "sit it out"; the alternative, rolling a sat-out quest's world effects back in
  the host's world, would break the host's game.]
- **Picking a line back up**: claims resume only where continuity holds, so a guest that sat
  out House for three stages is told the host went on without it and the quest stays its
  own (the existing "unshared" notice).

### 6.1 A device the host unlocked

[design, #9917] A device can keep "unlocked" in a variable of its own instead of a quest's: the
Sink's Central Intelligence Unit and its two light switches do, set when the player who holds the
holotape uses them [observed: `fnvtool script decompile`, OldWorldBlues.esm SCPT 0x0100F075,
0x0100F073, 0x0100F074]. The host sends such a variable when another script reads it by name
(`StoryReads`), but a guest's own use of the device read the guest's copy, and the guest was told
the device was locked. Now, on a guest:

- The OnActivate block of an object **its player activates by hand** reads the host's value of the
  object's own variables (`Game::guest_hand_value`). Nothing is written into the guest's copy.
- Not in any other block or a script's `Activate` (a flag that says "in use" on the host does not run
  the guest's screen), not for an actor (what an NPC gave the host once it has not given the guest),
  not for a variable the host did not send.
- What the object's own script wrote in the guest's game counts from then on, until the host's value
  is another than it was at that write; from then on the host's counts, also if it goes back
  (`Game::coop_apply_story_pages`). The guest compares after each received story page, even
  when several arrive in one frame. With nothing heard from the host yet, the value before the
  guest's first write stands for the host's. Leaving and loading a save forget these notes.
- Otherwise the host's value counts, 0 too: the guest plays the host's world, so a device only its own
  save had unlocked is locked there.

A guest gets the use of what the host has installed; installing is the host's for now, and the
holotapes are not handed out to guests.

**Known limit**: a guest that has a holotape of its own and puts it in unlocks the device in its own game
only. The host and the other guests still find it locked, and the wares an upgrade adds are added to the
guest's copy of the stock. Without Party mode this holds for every such device; with it the devices whose
script reads a story box's button already run on the host (§8). Scripts that open a screen
menu such as a workbench stay local.

## 7. The quest lines on a guest

[design] A guest shows "Quest added" and the objective-shown / objective-done lines for **every**
quest of the host's story, as the host's own game shows them, not only for the host's active
quest. The guest compares each quest entry of the story pages (`StoryEntry::Quest`) with the one it
had: the first shown objective gives "Quest added" and its objective, later changes give the
objective lines. Quest completed / failed keep their own message (`Progress::QuestEnded`, sat-out
lines excepted, §3). The quests heard before the story's first quest entry has come back unchanged twice (from its first return to its second is one full round of the host's pages, however long; the first may be a changed entry the host sent ahead of its round) are the host's old log and say nothing (`Shared::hear`); a host with no quest settles on its first entry coming back twice; the host's active quest keeps its own faster path (`QuestView`) and a memory of the lines shown (`story::untold`) keeps the two paths from
telling one line twice. Code: `engine/nvforever/src/coop/story.rs`.
A quest that ends or starts over (earlier stage, objectives gone) has its told lines forgotten, so
a restart is told again. When a quest's last objective and its end come in one page, a quest that
is not the host's active one shows only "Quest completed" [design].

[design] DATA > Quests labels shared host quests as completed or failed. The host's
active quest still drives tracking. Story pages carry the host's evaluated target
slots with reference cells and positions, and clear slots that go away. The compass
and both Pip-Boy maps route from the guest's location. Completed objectives lose
their markers. Story entry tag 4 is declared as required wire feature 8120 revision 1
in `engine/nvf-coop/features/quest-log-gaps.wire`, so builds with and without it refuse
each other cleanly at join. In a two-game check,
move a target through a load door and complete its objective. Check the compass,
both maps and journal, including completed and failed quests on a late join.

## 8. Party mode: everyone is a party, not guests of the host

[design] The host's lobby choice "Party mode" (a row on the Social tab of the Lobby menu, `lobby_settings.rs`; off by default; "Everyone plays as
equals: any player can talk to anyone and move the shared quests on.").
Off, the guest's conversation limits remain. Shared mechanisms below work in either mode.

**What limits a guest today** [observed in the code]:

- A guest talks only to trade, to play Caravan and to change casino chips: `Game::guest_lines`
  (`crates/fnv-game/src/coop.rs`), applied where its prompt is chosen
  (`engine/nvf-play/src/activate.rs`, `actor_action_in`: the NPC is only named otherwise), where
  its conversation opens (`Game::open_dialogue`: no force greet, no greeting line, a list of those
  lines only) and where its choices are built (`Game::build_choices`, `guest_choices`).
- Its own game runs that conversation, with its own quests, so its conditions and result scripts
  are not the host's world's: the host's quests are read through `HostStory` for placed
  references only (`coop.rs`, `host_story`).
- Its own quest changes are not the host's: a guest's game holds back the world's scripts
  (`world_logic_off`, `script_trigger.rs`), and its `SetStage` of its own save is never sent to
  the host; stages reach it only as the host's offers (`Progress::Stage`, `coop_joint`).
- A conversation is one NPC to one player (`coop_talk`, `Game::in_another_players_talk`).
- No script of its own starts a conversation with it: a StartConversation (force greet) on a
  guest is refused, because the host's game runs the same script with the host's player and
  holds that talk. For `fnv_game::coop::HOST_TALK_HOLD` (60) game seconds after such a refusal, E on that actor
  says "Wait for the host" instead of an empty prompt that does nothing (`Game::host_holds_talk`,
  #7518: Old World Blues' Think Tank opening left a guest with Doctor Klein named and nothing
  more) [design].

**With it on**, for every guest:

1. **The host runs the conversation** (`fnv_game::coop_party`, `nvf_play::coop_party`). The guest's
   game asks (`Open`, `Pick`, `Leave`, action game 41, `nvf_play::coop_tables::game::PARTY`); the
   host opens the greeting for it, picks its choices and answers with the lines said and the choices
   or the end. The host's world's topics, conditions and quest stages decide what is offered; the
   result scripts run in the host's world, so a `SetStage` or `CompleteQuest` moves the quest for
   every player through the quest sync above, as the host's own would. The guest's game says the
   lines (voice, subtitles, its own camera) and shows the host's choices; it runs no result script
   of them. A line the guest's own game always ran (trade, Caravan, chips) still runs there; its
   own choices follow (a cashier's chip amounts and payouts), and after a line with none the
   host's choices come back (#9070).
   A script's force greet of the guest's player (StartConversation, the way a story opens a
   talk: Old World Blues' Think Tank, #7518) is asked of the host the same way, with the topic
   the script named (`Request::Open`'s `topic`, wire message `T_GREET`, declared as the
   required wire feature 7518 in `engine/nvf-coop/features/party-force-greet.wire`, so builds
   that differ on it do not join); the host runs that topic, not the greeting
   (`Game::party_open_topic`). The host's refusal of it (busy: the host
   or another player already talks to that NPC) is logged and not put on the guest's screen,
   since the player asked for nothing; the script asks again as it would alone [design].
   A guest's activation of a world story object whose script shows a `MessageBox` in
   `OnActivate` and reads `GetButtonPressed` in `GameMode` (#8122, `fnv_game::coop_party_menu`)
   runs on the host the same way: the guest sends `Activate` (`T_ACTIVATE = 6`), receives
   `MenuReply` (`T_MENU_REPLY = 17`), displays the relayed box (`HOST_BOX`), and sends the
   chosen button (`Button`, `T_BUTTON = 7`), which the host passes straight to the object's
   `GameMode` block under `party_swap`. Declared as required wire feature `8122` revision `1`
   in `engine/nvf-coop/features/party-guest-menu.wire`, so builds that differ on it do not
   join [design]. The numbers `ShowMessage` gave for the box's text (`MenuThen::Shown::vars`,
   at most 9, each as its 64 bits, a number that is not finite sent as 0) go only to a guest
   that negotiated optional feature `8621` (`engine/nvf-coop/features/party-box-vars.wire`),
   in a box of its own kind (`MENU_SHOWN_VARS = 3`); the guest's game formats the message's
   text with them. Another guest gets the box as revision 1 sends it and shows the text's raw
   `%` codes, e.g. in a trap's refusal, whose text takes the skill needed as a number, as before
   #8621 [design].
   A script that reads its button in a MenuMode block instead has that block run first for the
   guest's pick, with the message menu's code (`Game::party_button_in_menu`, #9950), then its
   GameMode block unless a next box is up or the host has taken over that object's GameMode.
   The guest's button used to do nothing [observed: two-player run, 2026-12-24].
   The Sink and the Toaster read GetButtonPressed only in MenuMode 1001 and direct
   item calls there to the player [observed: `fnvtool script decompile`, OldWorldBlues.esm
   SCPT `0x0100F05D`, `0x0100F077`]. The inventory swap therefore gives the guest the trade.
   [design] Skip the guest MenuMode step for load doors and scripts whose message
   or uncoded MenuMode blocks directly reset health,
   cast on self, switch controls or write the player's position, angles, actor values
   or life state. At dispatch, suppress the same operations on the host even when
   the receiver was a variable. This does not roll back other script effects.
   MenuMode queries see the guest's message menu during the block. Queued host
   answers stay local. Host code mods receive no player item events for the
   temporary inventory. The guest emits its own events as it applies the deltas.
   **A talk or a box the use opens later** (#9950, `fnv_game::coop_party_use`): some scripts
   only set a flag in OnActivate, and their GameMode block then activates the object, which is
   its talk, or shows a box. A line of the talk may set the flag of a box too
   [observed: `fnvtool script decompile`, the same two scripts and OldWorldBlues.esm
   INFO `0x0100F07C`]. That block ran in the host's own next frame, so the talk opened on the host's
   screen [observed: a two-player run, 2026-12-24]. The extra run is for talking activators
   whose script has OnActivate, reads a button and does not open a separate screen menu
   (`Game::party_menu_object`). For a guest that negotiated the optional
   feature 9950 (`engine/nvf-coop/features/party-use-screen.wire`) the block runs once more in
   the guest's swap: right after OnActivate, after a pick, and when a talk through the object
   ends. A talk that ends immediately also gets this last run. It can start one further
   talk per request, so a script cannot keep opening talks in a loop. The guest finishes
   the previous lines before opening the next talk.
   The host announces it with party message 11 (`Msg::Show`: the sequence, the speaker, the
   activator; speaker 0 for a box) and the ordinary `Reply` or `MenuReply` of the same
   sequence follows. Sequences the host makes have the high bit set, so none is a guest's
   request. All that comes after is the messages of any talk or box.
   [design] With 9950, a guest that missed an ordinary box or list of choices
   returns a numbered `Leave` too. Its top two bits are 11 and its low 30 bits
   come from the request. Host announcements use 10 with a nonzero counter.
   Only the matching screen is released. A retry that offers the same box
   again owns the new number. Late item changes still apply once.
   A guest waiting for a newer use declines an older talk even if its header
   arrived before that use. Switching Party mode off closes Party conversations
   and cancels pending opens. Late replies still deliver committed item changes.
   The guest checks that the speaker is a placed actor or a talking activator it knows and that
   it is in no talk or menu; else it answers `Leave` with that sequence, and the host lets that
   talk go. A successful replacement invalidates the old sequence. A box waits until the
   guest is free. An unknown message gets a Leave for just that box. If the host is loading
   or lacks the guest's snapshot, it offers the held box again without trading. While
   the guest's talk or box is up, another guest cannot use the same talking
   device or answer an older box on it [design]. Its GameMode does not run in the host's frames, as it
   does not under a menu in a game of one player. If the guest leaves, starts its game again, is
   down or out of reach, or Party mode or the session ends, the block runs once with its talk or
   box dropped, so the host's screen never gets it (after a loading screen, when one is up); a
   guest still there is sent `Show` with an empty `MenuReply`, which closes its box. A guest that
   loads a save sends `Leave` with the sequence `0x80000000`: nothing of the host's is open there
   any more. Until a reply to a new request arrives on the ordered stream, old answers
   cannot open screens. Standalone grants still arrive, but a trade that takes anything
   and changes to the old character's traits are dropped. A full stream leaves unsent Party actions
   in order for that peer to retry, up to `MAX_UNACKED` more actions. Replacing a guest
   clears its unsent answers. [design] A replacement reliable stream with the same
   guest also closes both copies of Party screens on a 9950 link. It keeps the
   character. Answers still in the game's queue keep their item changes, with
   no replay of requests or greetings. An answer already lost in transport
   cannot be recovered this way.
   A busy speaker or blocking host menu prevents a new talking device use.
   A blocking menu also causes the host to offer its held device box again.
   If the host runs the same object's OnActivate block meanwhile, its GameMode runs
   in the host's frames again until the guest is done. A guest without the feature still
   gets the button change but no unasked screens [design]. DOWN also cancels
   that guest's talking device or MenuMode trade on the host. A button still in flight when the
   guest is revived cannot complete the old trade.
   Limits: what the swap does not carry (notes, health, actor values) is read from the host's
   player; a talk a script begins some frames later than the use is still the host's; when the host
   and a guest use one object at once its script has one set of variables, so the first answer to
   its box counts and the other does nothing, and a box a guest's line asks for then may open for
   the host.

   **Which menus reach the host** [observed: `Game::run_activation`, `party_routes_activation`,
   `party_menu_object`, `guest_panel_activated` and `run_frame_blocks`, #9023]. The menu relay applies
   only to the guest player's hand use in Party mode. It skips placed actors and references
   already running for the guest. The script must have an `OnActivate` block, call
   `GetButtonPressed` somewhere and have no call recognised by `opens_screen_menu`, or
   change a story quest ("Quest panels and terminals" below, #10012).
   The guest runs a crafting station's own button and screen menu locally. A linked panel
   that activates its door with the player also gets local frame time after its local press,
   so the guest travels. Both grants start **after** the routing decision on the first press.

   **Shared mechanisms with either Party setting** [design, #9023]. Ordinary guest
   world references get no frame blocks and `HostStory` carries no writes upstream.
   With optional feature 9023 revision 1 agreed on this link, a hand press on a placed,
   enabled ACTI can therefore use the same object request and `MenuReply`. A distinct
   activation tag (`T_MECHANISM = 12`, same sequence and reference as `Activate`)
   prevents a changed script from turning the request into a menu.
   Without agreement the old local and Party menu rules stand.

   [design] Share the compiled script's cached decision only across placements
   the script cannot name directly or through a link to self. Every use block
   must stay on self, with at least one group play across them. Allow local assignments,
   conditions on locals or own playback and player identity tests. Another block
   must read own playback or a local written by the press. Exclude linked travel
   panels, button and screen menus, and existing guest grants. This is a syntactic
   test. It does not prove which branch runs or what later world scripts do.

   [design] Check every later branch too. Alongside bookkeeping, allow literal
   group playback on self in frame and load blocks. Frame conditions may query
   playback, disabled state or identity against a fixed non-player reference
   on a local assigned only from the object's link. A qualified write to the
   same slot on this placement counts as a local assignment too. This check
   covers the script's assignments and leaves saved values unexamined. Counter
   access through a variable requires the same link assignment. A fixed counter
   write may not target a quest.
   No remote commands or inventory calls are allowed.

   [design] The host checks the sender, reach, space, current placement, script,
   availability, loaded cell and drawn rig. It runs only the reference blocks with
   the player as subject and action reference. Hand callbacks already ran on the
   guest. During this press the object's PlayGroup does not dispatch the host's
   JIP handlers. There is no character or inventory swap. Later blocks are ordinary world
   work. The guest waits for replicated playback, with no predicted pose, local
   latch or automatic retry. A refusal or a late answer cannot close the switch.
   The blocks read the playback the host's own press reads. A switch may act only
   while a group its own script started plays. An undrawn object reports no group
   [observed: `object_anims::drive`, `is_anim_playing`]. Refuse it until drawn.
   A refused press shows the guest nothing.

   A talking activator (an intercom, a Sink appliance) is talked to where it stands, while the
   actor that speaks through it may be rooms away. The request names that actor, as it always
   did, because a host's check on guests' messages drops one that names any other placed reference
   (`engine/nvforever/src/coop/social.rs`, `Party`). The host then finds the activator
   within reach of the guest that speaks for it (`Game::party_talked_to`), and the guest's game keeps the
   one its player used for the camera and the voice [design, #9917]. The host replays the lines
   at the resolved activator. Other guests listening in still use the speaker's position
   for playback, since the speech message has no activator. The ordinary open request is unchanged: a host
   without this still refuses such a talk as too far, and a guest without it gets the talk
   with its view on the speaking actor.
2. **Items are the guest's.** For one request the host's game seats the guest's items in the
   player's place: a condition on the player's items is asked of what that guest carries, a script's
   RemoveItem and AddItem change the guest's items, and the change goes back to the guest in the
   answer. The host's items never move. So the player holding a key item is the one who delivers it,
   and a player without it is not offered the line. Rewards (items, caps) are the guest's alone,
   not a hand-out for the party; XP and quest completion go to everyone as quest sync gives them.
3. **The host checks every request** (`Game::party_open`, `party_pick`): the NPC is within 400 units
   of that guest's actor (a running talk may stretch to 1000: the guest's game ends its own talk
   when the two walk 600 apart), nobody else (the host, another guest) is in a conversation with it
   (the `coop_talk` rule), the choice is one the guest was offered and can still be said with the
   guest's items now. A refusal says why on the guest's screen (busy, too far, nothing to say).
   The host's Pip-Boy holds no guest: while one of its pages is open (inventory, stats, data,
   repair, weapon mods) the host's game sets it aside for the length of the guest's request and
   puts it back, sending no menu event, so the guest's lines are said through
   (`Game::party_held`, `party_swap`). When the guest's run leaves another menu open on the host
   (a campfire's recipe menu, #8569), that menu replaces the Pip-Boy as a second menu does and
   the Pip-Boy is closed for the host with its close event, so the arm lowers and the new menu
   takes input; a message box, tutorial or book waits over it as it does outside Party mode
   [design, #9274: closing is simpler than holding the guest's menu until the host leaves the
   Pip-Boy, and the host can always leave the new menu]. A message box that a line of the guest's
   talk shows by script does not end that talk: the run sets it aside, says the rest (the line's end
   script, its follow-up or its choices) and puts it back for the host to close
   (`Game::party_run`) [design: a player alone closes the box and the talk goes on; known limit: the
   box is on the host's screen, not the guest's, and the guest's next pick waits until it is
   closed]. Any other host menu (a container, barter, wait, message
   box) or a loading screen holds the request: the host answers `HostBusy` (refusal code 8,
   declared as the required wire feature 8167 in `engine/nvf-coop/features/party-host-busy.wire`),
   which the guest shows as "The host is busy. Try again in a moment." and may ask again; a pick
   held this way keeps the guest's talk and its choices. "Someone else is talking to them." is
   only for an NPC that is in another player's conversation. Before #8167 every host menu was
   refused as that, so a host reading its Pip-Boy after a talk left the guest refused by an NPC
   nobody was talking to [observed: player reports R-LXEATMBF and R-ZTLSEJES, the refusals came
   exactly while the host's Pip-Boy was open; the host's own talk had ended and was not held].
4. **Quest sync is not required.** The host's world advances whoever moves a quest; what a guest's
   own save keeps of it follows that guest's Quest sync choice, as today (a guest with it off talks
   to anyone and moves the host's quests, and its own save takes none of the stages).

**Quest panels and terminals** [design, #10012] (`fnv_game::coop_party_menu`). With Party mode on:

- An object whose OnActivate block changes a story quest (a Set of its variable, SetStage,
  StartQuest, an objective) runs on the host as the message-box objects above do, the using guest in
  the player's place: its corner message or box goes to that guest, the items it takes are that
  guest's. HELIOS One's Reflector Control Panel (REFR `0x000E07DF`) is one of about 20 kinds in
  FalloutNV.esm [observed]. Doors, and objects whose block does what only the user's own game can
  (Activate, a conversation, the controls, a menu on the screen), stay the guest's own.
- A terminal's list is asked of the host's quests, and is asked again twice a second while it is
  open. A picked item whose result script changes a story quest is run by the host (`Terminal`,
  `T_TERMINAL = 9`), which checks the reach, that the terminal has that menu and that it lists the
  item; the guest's screen shows the item's text, note and sub menu.

Off, an object is as it was: a guest's use changes only its own game. A terminal's item, and with
Party mode on every item the host does not run in the guest's place, is §9's.

Before, the panel ran in the guest's game on the guest's quests: it said that the console is
unresponsive while the host's satellites were configured [observed: two games on one build].

**Quest weapons, what a quest supplies and held items' quests** [design, #10012]
(`fnv_game::coop_quest_tools`), Party mode or not, found in the scripts and never by name; in
FalloutNV.esm Euclid's C-Finder is the only one of the first two [observed]:

- A weapon whose OnFire block starts a quest: that quest and the objects its scripts place run in the
  game of the player who fired, reading the other story quests as the host has them. The explosion
  goes off in the host's world (`Blast`, `T_BLAST = 10`: only one such a weapon makes, near the guest,
  at most one per guest every 2 real seconds), so it hits the host's world's actors. A guest
  leaving or starting over takes its queued strikes and cooldown with it. With the host's player in another
  space the host sends it back and the guest sees it alone: it hurts nobody.
- A quest whose GameMode gives the player an item once the player has none: each guest asks that of
  its own items and the host's quest variables, and the host's supply is no longer handed out to
  everyone. **One charge a day, and none while one is held, is the original's own rule** [observed:
  SCPT `0x000E282C`, single player too]: the day of a strike is each player's own.
- A quest whose script is what makes an item work while the player has it: each player's game runs it
  for its own player, at the quest's own delay and once per hour that player waits, and an item it
  uses up is that player's own loss. The rule: GameMode blocks alone, without a variable; conditions
  that ask only about the player, one of them how many of an item they have; and under that one only
  calls that change the player (a cast on them, at least one; an item taken from them; a message; a
  sound; a misc stat). Of the 490 quest scripts of the ten masters two fit: the Vault 13 canteen's
  (ClassicPack.esm QUST `0x00174095`) and that of the auto-inject stimpaks and the Snakebit
  Tourniquet (LonesomeRoad.esm QUST `0x0100CDCE`) [observed: FNV 1.4.0.525, every quest script read
  with `fnvtool script decode --all`, 2027-01-01]. Tale of Two Wastelands 3.4 changes both scripts, and
  they still fit [observed: the same way, same day].

Not covered by the last: the auto-inject stimpaks still do nothing for a guest, because their part of
the script also asks whether the player is in combat. `Game::player_in_combat` asks this game's own
actors, and those in a guest's game notice nobody [hypothesis: read in the code, not run]. Hours only
the host waits raise a guest's needs without a run of these quests [hypothesis: read at the engine's
`guest_hours_passed`, not run]. Quests that keep variables (Old World Blues' stealth suit, the
add-ons' perk quests) stay the host's.

Known limits of the strike [observed: two games on one build]: it has no attacker, as any explosion a
script places, so it hurts the host's player whatever Friendly fire is set to; and it does not hurt the
guest who called it, who stands in its range in single player at their own risk.

Both parts' messages are the required wire feature 10012
(`engine/nvf-coop/features/guest-quest-tools.wire`). Not covered: weapons whose OnFire block itself
changes the world or a quest (the detonators, SCPT `0x0014F50C` and `0x00130042`).

**Where the player is, in a guest's talk** [design, #8918]: a line's condition on the player's
place (GetInCell, GetInSameCell, GetDistance, GetInWorldspace, IsInInterior, GetInZone, with the
player as the reference run on or as the parameter) reads the guest's actor in the host's world
while the host runs that guest's request (`Game::party_place_of`, `PartyState::acting_at`): the
player of that talk is the guest, who stands beside the NPC; the host may be anywhere. In the
original there is one player, who is always where its conversation is. A result script's own
call (`player.GetDistance` in a script) still reads the host's player. When the host answers a
guest `NothingToSay`, it logs why, one line: what the opening said (the NPC not there, out cold),
else each greeting written for that NPC with the conditions that held it back
(`Game::why_nothing_to_say`, the editor's dialogue debugger `editor why` judged as the guest's
talk was). [observed: player report R-7NG75J5N, 0.10.0: a guest beside Trudy at objective 20 of
Ghost Town Gunfight was answered `NothingToSay`; which of her conditions refused it is not known
yet: the next report's log names it.]

**What stays the host's** [design, a first step]: what is not an item, a stage, the character values
a guest tells (below) or the player's place in a condition (above). Conditions on the player's level, equipment and factions, and result
scripts on them, read and change the host's character. A story NPC's talk is not held for the other players to come near
(`story_gate`), and the NPC does not turn to the guest. The result script of a line runs when the
line is picked, not when it has been said.

**Menu lines are left out for a guest** [design, a first step]: the casino, barber and surgeon menus open
on the screen of the game that runs the line, and the host runs a guest's lines. So they are not offered
to a guest in Party mode (`Game::party_host_only`), and a pick of one is refused. Trade, Caravan, chips
and the repair and crafting menus stay the guest's own: such a line runs on the guest's game
(`Game::guest_lines`), as without Party mode.

**A doctor's services are the guest's own** [design, #9275]: a heal, a cure, a rad removal and a clinic
doctor's implant (a line that gives the player a perk, `crate::coop_services`) are offered to a guest
as the host's world offers them, and picking one runs it on the guest's game, as without Party mode:
the guest pays, is healed or gets the perk, and the doctor's procedure runs there. One that says
Goodbye ends the talk there and the host is told. The host refuses to run one itself (it would heal
the host and run the doctor's procedure on the host's player). Before, `party_host_only` left them all
out, so a guest asking Doctor Usanagi for an implant was offered no surgery. The same list
(`Services::lines`) holds a Strip casino's weapon check at the door (the Tops greeter's lines, which
activate a frisking trigger), so a guest in Party mode is now offered that line too and is frisked in
its own game, its weapons held by its own checkpoint (`Game::coop_check_in`), as a guest without
Party mode is; the host refuses to run it, as it would frisk the host's player. Before, Party mode
left it out with the doctors' lines.

**Karma, reputations and perks a result script changes** [design] (#8660) are changed on the stand-in character;
the host's own come back with the swap and the change goes to the guest (`Msg::Traits`, after the reply), whose game
makes it (`Game::party_apply_traits`). With Shared faction standing on, a reputation change is made on the host's
standing instead. A companion perk goes to the host (`coop-shared-progress.md` §4.1). A perk counts as the host's story
and is taken back when the guest leaves, unless its claimed stages keep it.

**Lessons: a perk an NPC teaches** [design] (`fnv_game::lessons`). A line whose scripts only give the
player unplayable perks, with a message, a screen tint or variables, is over for the whole world once
one player had it, by Say Once (INFO 0x0008F070) or by a quest variable it sets itself (0x0015CA8E)
[observed: FalloutNV.esm, `fnvtool dialogue lines` and `fnvtool script decompile`], while the perk is
that one player's. In a co-op game neither holds such a
line back from a player without its perk; the line's other conditions do. Unchanged: a player who has
the perk, a game alone, a line that also gives an item, sets a stage or takes a payment, and a
companion's perk. A player who lost such a perk to a script can ask again in co-op.

**Never twice** [design]: karma and perks from a quest stage's script, or from the line that set a stage, are sent
with that source (`coop_joint::Source`). The guest marks them in its claim ledger (`ClaimLedger::live`, saved with the
character), and the replay of that source in its own world leaves them out, once. An award that arrives after the replay
gave it is dropped, once (`ClaimLedger::paid`). Karma and perks with no source are never left out. Reputation needs no
mark: a guest's own save takes none of it live, only from the replay. Karma changed as an actor value (not `RewardKarma`)
is sent without a source.

**Known gap** [design, a first step]: the host checks a key item against the item list the guest sends
(`Msg::Items`), which it cannot verify, so a guest that lies about its items can be offered a line it should not
be. This fits the trust model of the rest of co-op (a guest's save and its own state are its own); a check against
what the host last saw the guest carry is a follow-up.

Unit tests: `crates/fnv-game/tests/coop_party.rs`, `engine/nvf-play/src/coop_party.rs`, `lobby.rs`.
Needs a two-player run to prove: see the pull request.

Skill, S.P.E.C.I.A.L., karma, perk and fame and infamy conditions in a guest's talk read the guest, not the host: the guest tells its values (`Msg::Stats`) before each request and the host seats them for the player while it runs the guest's line (`Game::party_set_traits`, `party.stats`). The host keeps the values within the game's ranges and the perks the data knows; it cannot see the guest's save, so the guest's word stands within them. Fame and infamy (per reputation, within 0 to 100000) are told with them.

So is the guest's body (#10055): Health and its share of the base, the limbs' conditions, the radiation level and whether it has an addiction (`coop_party::body_codes`). Only conditions read it (`GetHealthPercentage`, `GetActorValue`, and `GetQuestVariable` on a variable a doctor quest's cure stage clears): a doctor offers the guest a heal, a limb repair, rad removal or a cure by the guest's own state, and the heal at the price for the guest's own health [observed: FalloutNV.esm, the doctors' lines ask these of their target, the addiction of the quest Generic's variable]. A result script's own call still reads the host's body, which is the one it would change. A guest of an older game says nothing of its body, and the host's is read as before; an older host leaves the new numbers out. Test: `coop_guest_services.rs`.

The guest's perks stand for the player's only as conditions read them: while a guest's line runs (`party_swap`, and a companion leader's turn, `coop_with_leader`) the player's perk abilities and perk weights are not brought up to date (`Game::guest_acting`), so the host's own trait abilities stay on and no guest trait's ability is cast on the host's player (#8166). [documented: #6142] Old World Blues' Skilled's ability runs `player.ModActorValue` +5 on every skill in its ScriptEffectStart and never takes it back, so before this each guest open or pick that swapped left the host another +5 on every skill [observed: report R-ZTLSEJES, `perks: 0x00000014: NVDLC03TraitSkilled's ability NVDLC03TraitSkilledAE on` around a guest's `party mode: … asks to talk`]. Tests: `coop_party_perk_tests.rs`.

## 9. A guest's choice in a terminal

A terminal's menu item runs a result script, and most of these change the world: they unlock a
linked door or safe, switch turrets off, enable or disable references, move a quest [observed:
FalloutNV.esm and the add-on masters, TERM result scripts, read with `fnvtool script decode`:
384 items in 236 terminals; 64 call Unlock, e.g. DefaultUnlockTerm's TERM 0x00064B85, 44 SetUnconscious, 28
SetStage]. A guest's game ran the script in its own copy of the world only, so the host's door
stayed locked and the host's state then locked the guest's again.

[design] With or without Party mode, for each item the guest's own game runs. One that the host runs
in the guest's place (§8, "Quest panels and terminals": Party mode on, a script that changes a story
quest) is not told a second time:

1. **The guest runs the item as before** (its items, notes, messages, the menu) and tells the host
   its choice (`Msg::TerminalChoice`, `T_TERMINAL_CHOICE = 14`, action game 41): the terminal, the menu (its own
   form or a sub menu), the original TERM slot and whether it holds the terminal's password note.
   The host looks up that slot in its current menu and refuses a removed slot.
   The guest sends its character and items as they were before the script ran first
   (`Msg::Stats`, `Msg::Items`). A slot outside the byte range or more than 800 item kinds
   leaves the choice local. The choice carries no XP amount and has no separate reply.
2. **The host runs that item's script in its own world** (`Game::coop_terminal_choose`,
   `crates/fnv-game/src/coop_terminal.rs`) when the reference is a terminal that is there and within
   400 units of the guest, is open (unlocked, hacked, or the guest says it holds its password note and
   the terminal has one), leads to that menu, and lists that item now with the guest in the player's
   place. A condition on the player's notes (GetHasNote) is the guest's word: the host does not know
   its notes. The message names an item, never a script, so a guest runs only what the terminal offers.
3. **What the script does to its user is the guest's alone**: the script's own calls for a note,
   experience, a perk, reputation, a map marker, a message, a sound, a menu or the player's controls do
   nothing on the host (`Game::terminal_users_own`), and item changes are made on the guest's items and
   dropped. A script it sets off (a stage's, an activated object's) runs whole. A stage it sets runs
   with the host's own perks, karma and reputation (`Game::terminal_stage`; VES34Vault's stage 30 changes a
   reputation [observed: FalloutNV.esm, QUST stage scripts, read with `fnvtool script decode`]); the items such a
   stage gives go to the guests as hand-outs, and the host's own items never change.
4. **Once** [design]. Check the sequence per guest, require a fresh character report and consume
   only the matching item list. Run ready choices in Party stream order. While loading or
   waiting for the reward seed, keep at most four per guest and drain them before new requests.
   Drop them on departure, restart or loss of a usable pose. Check reach again at execution. A hidden
   link does not grant entry just because it has a script. A script that spends the key can
   still open its child for the same guest at that terminal. A refused pick or another action
   there without a new link keeps the entry. Leaving reach, a reset or a lost link clears it.
5. **Stage rewards, sync on or off** [design]. On a shared choice only the host
   awards positive script XP from nested runs. The guest still runs the item,
   including its own XP, challenge rewards and any losses. The host's actual
   gains go into the usual loose or completion award for everyone eligible.
   Even if two guests choose the same one-time stage, only one host gain pays.
   A refusal, a dropped request or an already finished stage earns no new
   shared XP. Silence cannot distinguish refusal from a late award.
   Only the host pays caps granted directly to the player by a stage on a shared
   choice. The guest takes them with the early or full award, even if it picks
   the item after payment. Caps without a host completion stay unpaid. The
   item's own calls, transfers and quest notices keep their existing rules.
   [design] A container return cannot offset a stage's cap grant. For an ordinary
   item from a stage first run through a shared choice, match actual units in
   either order. A failed local condition pays zero. Claiming the stage keeps
   the local grant in the save. For repeatable stages, pair successive runs
   with successive gift batches for that stage. Earlier saves keep their
   protection against hand-outs for stages already done.
   Replay skips karma the stage gave locally. The host's code mods see no
   player item events from the temporary inventory. A drop before dispatch
   preserves addressed offers, gifts and endings in the bounded catch-up.
   During catch-up a joining slot's gifts and endings wait for its character
   ID so a return can receive the stage first. A full reliable stream leaves
   the unsent part of a deferred or returning character's queue in order for retry.
   So does a slot that may hold another run: that queue goes back to its character.

[design] Optional feature 9684 revision 4 uses the original slot in the existing
item byte. Missing or unmatched revisions leave choices local in either direction.
Queue the snapshot and choice together only on the established stream that
agreed to them. A replacement stream cannot inherit them. With 8652, live
and catch-up copies have the same award number and amount. The saved receipt
deducts only what arrived early. Without 8652 the usual unnumbered reward
rules apply, including no replay protection for loose XP.
An award counts as delivered only when the guest acknowledged it (#11273). When the
host notices a lost guest, and when that guest's reliable stream ends (it says Hello
again, or leaves), what it did not acknowledge goes first into its character's catch-up
(`net::Event::Unacked`, `CoopProgress::keep_unacked`). If only the acknowledgement was
lost, the guest refuses the second copy by its number. Without 8652 an unacknowledged
award is not sent again, as the guest could not tell the two apart. Gifts, stage
offers and quest endings lost the same way are not kept yet. A guest who leaves
before delivery needs the same host run and its retained catch-up. Loading
the host starts a fresh ledger.

**Known gaps** [design, a first step]: an actor a terminal tells to attack the player attacks the
host's player; an item listed by the guest's own quest variables but not by the host's is refused
(logged as `co-op terminal: ...`); an item a stage gives reaches the guests but not the host's player
(no stage a terminal sets in the masters gives one [observed: the same read]).

Tests: `crates/fnv-game/tests/coop_terminal.rs`, `engine/nvf-play/src/coop_party.rs`,
`engine/nvforever/src/coop/social.rs`, `engine/nvf-coop/src/net/tests/negotiation.rs`.

[observed: three two-player runs, 2026-12-30, two copies of the game on one PC, a build of this
change joined with others, quest sync off]

- With the host about 810 units from the guest, the guest's choice at a wall terminal (0x000E85F7)
  unlocked its door (0x000E5F55) in both games, and the host opened it.
- The guest's choice at the Vault 34 terminal (0x0013E318) completed VES34Vault in both games, and
  each player got its XP once. A second pick of the same item was refused by the host.
- A door the guest unlocked stayed unlocked for the host after the guest had left.

Not tried in a game yet: a hacked or password terminal, sub menus, caps and items from a stage,
quest sync or Shared faction standing on, and a second guest.
