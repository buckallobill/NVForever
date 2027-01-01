# Co-op: a guest who enters a place before the host (#6200, #8260)

The host's world runs every script and trigger of a co-op game; each other player is a
stand-in actor in it (`fnv_game::Game::coop_actors`). A guest's own game holds its placed
trigger volumes (`nvf_play::script_trigger`, `held_for_guest`). This note says which trigger
volumes a stand-in sets off in the host's world.

Before, a stand-in set off only the triggers that ask the player's perks
([coop-perk-triggers](../design/coop-perk-triggers.md)). What any other trigger brings in,
opens or starts for the player's step waited for the host's own player, so a place a guest
reached first was half set up. The cell's OnLoad blocks were never the problem: they run
when the host loads the cells around the guest (`Game::set_coop_cells`).

## Who sets off a trigger volume [design]

| The trigger's script | Set off by |
| --- | --- |
| asks `player.HasPerk` and names no story (a perk trigger) | each player, for itself, once |
| only sets the world up (below) | any player, for all |
| an arena's, while a guest's fight is on (below, "Arena fights") | the guest who signed up, as the player; nobody else |
| one that locks an arena's door behind whoever steps out, fight or no fight | any player |
| anything else: it moves or reads a quest, or does something to the player | the host's own player |
| any, where the volume is the model's own (a trap) | each game's own player, as before |

A script **only sets the world up** when all of it, not the trigger block alone,

- calls nothing but functions conditions may use, which only read [documented: GECK wiki,
  Condition Functions], and a fixed list of functions that act on the reference they are
  called on (`WORLD_CALLS` in `crates/fnv-game/src/coop.rs`: Enable, SetOpenState,
  AddScriptPackage, StartCombat and the like). The player's controls and view, the map, the
  music, the weather, notes, reputation, faction relations, saving and every extender function
  are not on it. Nor is speech, whose lines have result scripts, nor Activate, which runs
  another script;
- does nothing to the player, by name, by a variable that holds the player, or by
  GetActionRef (whoever walked in). `StartCombat player` is allowed: the fight is with the
  player nearest the attacker, as in a random encounter;
- names no quest and calls no quest function, sets no global, and gives nobody a Dialogue
  package;
- acts through a variable only on what the script itself shows it holds: a reference it names,
  a linked reference, itself or what it places;
- sets variables only of references whose own script passes these tests as well;
- reaches nothing of the story's. It reaches the references it names for any use, those linked
  from it where it asks for a linked reference, on down the chain, and the enable children of
  all of these. None of them is named by a quest's script, a stage result or a dialogue
  line's result script, and none has a script or a package that moves or reads a quest, acts on
  somebody the story names, or acts on another that does. The same goes for a base it places and a
  package it gives;
- shows no message that would be lost: a message box, one with buttons and one with variables to
  fill in are not passed on to a guest, and a trigger that spends itself would never show it
  again;
- is itself named by no script that moves or reads a quest, and sets no variable of a reference
  that such a script names: the quest may wait for it.

A script that fails one of these waits for the host, as every trigger did before. So a mistake
in this rule leaves a place as it was, and does not move the host's story or player.

**Random encounters** (#8260). The trigger of a random encounter (`Game::coop_encounters`: an
ambush brought in, or the trigger that tells a den somebody came) passes by the same tests,
with one difference: it may name the encounters' own quests, where those quests' scripts pass
the first two tests, and whom such a quest names is not the story's. A shared encounter runs
in the host's world, with its variables there, so every player meets the same one. A perk
trigger keeps its per-player rule even in an ambush. Other triggers that act on the player
stay the host's.

## How it runs [design]

- `OnTriggerEnter player`, `OnTrigger player` and `OnTriggerLeave player` take the guest's
  step. The action reference stays the guest's own actor, in perk triggers too: a script that
  hurts or moves whoever walked in does not reach the host's player. `IsActionRef player` is
  true for it.
- `player.HasPerk`, `ShowMessage` without buttons and `PlaySound` are those of the player who
  walked in, over the messages the perk triggers already use (`Effect::Shown`,
  `Effect::Heard`). Nothing on the wire is new. A plain corner message is shown to that player
  alone: the host does not see it then, nor later if the trigger spends itself.
- The players are one side. The Enter runs for the first of them in and the Leave for the last
  one out, and OnTrigger runs once a frame, so a host who comes to where a guest already stands
  does not set the trigger off again. One who comes after everybody left sets it off again, as
  a single player's return does; such scripts keep a variable or disable themselves.
- A guest who goes down in the trigger, loses its link for a moment or is behind a loading
  screen is still in it, though its actor counts as dead or absent in the host's world then:
  no Leave, and no second Enter once it is up or back. Where it is then decides as ever.
- A guest is in a trigger only in the trigger's own worldspace or interior: the host has the
  cells round every player loaded at once, and two places can share coordinates.
- A guest whose cell unloads behind it, or whose game ends, leaves the trigger with its Leave,
  as the host's player did until #10248 (#2449); the host's player is now kept inside while
  away (trigger-occupancy.md §5).

## Facts from the game's data

- [observed: FalloutNV.esm, `fnvtool esm decode FalloutNV.esm --schema schemas/fnv --formid
  00124125`] The Goodsprings trigger 0x00124125 is a placed box with a linked reference,
  0x0011E6E6.
- [hypothesis: this rule repeated over FalloutNV.esm's records and script sources with a
  throwaway reader, not with the engine] Of 1,393 placed references whose script has a trigger
  block, about 92 pass (54 scripts), random encounters' triggers among them. They open or
  close doors, bring in, wake or move creatures, and drop rocks. Most of the others name a
  quest, or bring in somebody whose script counts for one.

## Not covered

- What a random encounter shows from a GameMode block is shown to the host: nobody walked into
  anything. The block's distance and cell questions already take the nearest player.
- An encounter's trigger that starts a quest (StartQuest) waits for the host.
- A trigger whose script makes somebody speak (Say, SayTo) waits for the host.
- A trigger with a message box, or a message with buttons or variables to fill in, waits for the
  host. (In a perk trigger such a message is dropped for a guest, as before.)
- A save made while a guest stands in a trigger: the guest's Leave after the load is not the
  player's.

## Arena fights [design]

`fnv_game::coop_bout`. The Thorn's fights are one object's script (SCPT 0x00134FF0) [observed:
FalloutNV.esm, `fnvtool script decompile`]: a line marks in the quest that the player fights, the
script then moves the player into the cage, triggers for the player bring the beasts on, and they
fight the player. With "the player" the host's, a guest that signed up sent the host into the cage
from another town and stayed behind [observed: a two-player game of NVForever, 2026-12-31; the
original has no co-op].

- An **arena** is a quest's variable that a line's script gives a value, and an object's script
  that moves the player in GameMode while the variable has it and that starts combat with the
  player. In the official masters that is the Thorn alone (20 lines) [observed:
  `the_thorn_is_the_masters_only_arena`].
- While a guest's fight is on, "the player" in the scripts that ask the variable is that guest's
  actor: moves (sent to its own game), factions, combat, trigger blocks, who set a trigger off.
  A run about another player (one who hits the audience) is still about that player.
- The move into the cage takes the fighter alone, the host's own fight too.
- Triggers that change the fight without asking whether the player is in it (a bet's) are closed to everybody meanwhile.
- A fighter that died and came back more than 512 units off, or that is missing for 20 seconds,
  has lost: the variables, doors and beasts are put back as before the sign-up, as loading a
  save would do alone. The fight is kept in the save for the same reason.
- When the fight begins the script also restrains the host's companions that are in the arena's
  cell, and tells them to wait; a won fight, the walk out (SCPT 0x00135B40) or the trigger that
  locks the cage (SCPT 0x00135ACF) lets them go [observed: FalloutNV.esm, `fnvtool script
  decompile`]. A fight that is called off lets go whoever the arena's scripts restrain, but for
  those restrained before the sign-up. They still wait, as after any fight there.
- The script puts the fighter into one faction (0x001347CC) and the beasts into another
  (0x001347CD). The last beast's death (SCPT 0x001347D1) takes them out, "the player" among them
  [observed: FalloutNV.esm, `fnvtool script decompile`]; when somebody else kills that beast, this
  is not the fighter. So when the fight ends, won, called off or otherwise, the fighter and the
  beasts are in the factions the arena's scripts give only as they were before the sign-up.
- Not covered: who is paid. Red Lucy pays whoever talks to her first.
