# Split screen: release check by hand

What the two smoke scenarios (`split-screen-p2-joins`, `split-screen-p2-picks-and-stays`)
cannot see: the halves on screen, a real second controller, sound and the HUD's scale.
Run it on the release build, Windows, two controllers (any two Xbox-style pads), the
Co-op switch on (Gameplay, Co-op). About 15 minutes. Design: docs/design/split-screen.md.

Write PASS/FAIL beside each line; a FAIL gets an issue with the run's log and
`<home>\split\p2-console.txt`.

## 1. Start

- [ ] Main menu: **Split Screen** is offered and loads the newest save.
- [ ] Both halves appear (top/bottom by default); a black backdrop covers the rest of the
      monitor; the taskbar is hidden under them.
- [ ] Player 2's half shows a black menu with the Load Game page: four premades (Ranger,
      Bruiser, Talker, Scout), `Premade - Current character`, and any of player 2's own saves.
- [ ] The corner message names who has which controls (Player 1: keyboard and mouse ...
      Player 2: ...).

## 2. Controllers and keyboard

- [ ] Pad 2 moves player 2's menu; pad 1 and the keyboard/mouse do **not**.
- [ ] Pick a premade on pad 2: player 2's half loads into player 1's world near player 1;
      player 2 **stays in** (the #5497 bug: it used to quit 6-14 s after picking).
- [ ] Keyboard, mouse and pad 1 drive player 1 only. Clicking into player 2's half does not
      steal input from player 1 (focus goes back to player 1's window).
- [ ] Pad 2 drives player 2: walk, look, jump, draw and fire a weapon, open the Pip-Boy.
- [ ] Unplug pad 2 and plug it back: player 2 gets it again.

## 3. Playing together

- [ ] Each half sees the other player's character moving and animating.
- [ ] Both fight the same enemy; damage and its death show on both halves.
- [ ] Player 2 talks to an NPC: its conversation plays on its half; player 1's half quietens.
- [ ] HUD and menus fit each half (not cut off, not tiny); the compass and crosshair are
      centred in their own half.
- [ ] Field of view looks normal, not stretched (try Display → Split screen layout: side by side too).
- [ ] Walk both players apart into different areas: both keep running, no long hitch.

## 4. Loads and saves

- [ ] Player 1 loads a save: both games restart, player 2 joins again on its own.
- [ ] Player 2 saves its game; next session the save is still on its Load Game page and
      was not overwritten by the premades.
- [ ] Player 1 changes area (door to a cell): player 2 follows / stays connected.

## 5. Leaving

- [ ] Back on player 2's picker ends split screen; player 1 gets the whole screen back and
      keeps playing.
- [ ] Turn split screen on again from the Co-op screen (Add Player 2): works a second time.
- [ ] Quitting player 1's game closes player 2's (no window left behind, no stray
      `nvforever.exe` in Task Manager).
- [ ] No firewall prompt appeared at any point (the lobby is 127.0.0.1 only).
