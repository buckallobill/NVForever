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
- acts on no reference that a quest's script, a stage result or a dialogue line's result
  script names, its linked reference included;
- sets variables only of references whose own script passes these tests as well.

A script that fails one of these waits for the host, as every trigger did before. So a mistake
in this rule leaves a place as it was, and does not move the host's story or player.

**Random encounters** (#8260). The trigger of a random encounter (`Game::coop_encounters`: an
ambush brought in, or the trigger that tells a den somebody came) passes by the same tests,
with one difference: it may name the encounters' own quests, where those quests' scripts pass
the first two tests, and whom such a quest names is not the story's. An encounter runs once in
the host's world, with its variables there, so every player meets the same one. One whose
trigger also does something to the player stays the host's.

## How it runs [design]

- `OnTriggerEnter player`, `OnTrigger player` and `OnTriggerLeave player` take the guest's
  step. The action reference stays the guest's own actor, in perk triggers too: a script that
  hurts or moves whoever walked in does not reach the host's player. `IsActionRef player` is
  true for it.
- `player.HasPerk`, `ShowMessage` without buttons and `PlaySound` are those of the player who
  walked in, over the messages the perk triggers already use (`Effect::Shown`,
  `Effect::Heard`). Nothing on the wire is new.
- The players are one side. The Enter runs for the first of them in and the Leave for the last
  one out, and OnTrigger runs once a frame, so a host who comes to where a guest already stands
  does not set the trigger off again. One who comes after everybody left sets it off again, as
  a single player's return does; such scripts keep a variable or disable themselves.
- A guest whose cell unloads behind it, or whose game ends, leaves the trigger with its Leave,
  as the host's player does (#2449).

## Facts from the game's data

- [observed: FalloutNV.esm, `fnvtool esm decode FalloutNV.esm --schema schemas/fnv --formid
  00124125`] The Goodsprings trigger 0x00124125 is a placed box with a linked reference,
  0x0011E6E6.
- [hypothesis: this rule repeated over FalloutNV.esm's records and script sources with a
  throwaway reader, not with the engine] Of 1,379 placed references whose script has a trigger
  block, 198 pass, random encounters' triggers among them. They open or close doors, bring in,
  wake or move people and creatures, and drop rocks. Most of the others name a quest or
  somebody a quest's scripts name.

## Not covered

- What a random encounter shows from a GameMode block is shown to the host: nobody walked into
  anything. The block's distance and cell questions already take the nearest player.
- An encounter's trigger that starts a quest (StartQuest) waits for the host.
- A trigger whose script makes somebody speak (Say, SayTo) waits for the host.
- A message with buttons, the box flag or format arguments is dropped for a guest, as in a perk
  trigger.
- A save made while a guest stands in a trigger: the guest's Leave after the load is not the
  player's.
