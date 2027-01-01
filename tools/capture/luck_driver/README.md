# LuckDriver: types console lines into the original game

A small plugin for the xNVSE script extender, used for our measurements of the original game
(Windows, Fallout: New Vegas with xNVSE). It reads console lines from a text file, runs them
through the game's console and writes a log with times. It changes nothing in the game by
itself; the lines it is given can. The name is from its first use, the casino Luck measurement.

The two sources are here as they were built. No built DLL is included.

| File | What it is |
|---|---|
| `LuckDriver-plain.cpp` | the first version |
| `LuckDriver-fast-timer.cpp` | the same, and at its start it asks Windows for the finest timer, so that short waits last no longer than asked |
| `build.bat` | the build |

## Build

Visual Studio 2022 Build Tools with the C++ tools, 32-bit (the game is a 32-bit program). Copy
the version you want to `LuckDriver.cpp` beside `build.bat` and run `build.bat`. Put the
`LuckDriver.dll` it makes into `Data\NVSE\Plugins` of a separate test copy of the game: the
plugin writes its files into the game's folder.

## Use

Put `LuckDriver.in.txt` into the game's folder, before the start or while the game runs. The
plugin looks for it every second frame, renames it to `LuckDriver.run.txt` and runs its lines
in order, all in one frame until a line waits:

| Line | What it does |
|---|---|
| `!log text` | writes the text to the log |
| `!wait N` | waits N frames |
| `!waitload` | waits until a save has loaded or a new game has begun |
| `!quit` | leaves the game (the console's `qqq`) |
| anything else | is run as a console line; the log says `ran` or `FAILED` |

`LuckDriver.log` has one line per event: milliseconds since the plugin loaded, the frame, the
text. It also notes the first frame, loads, a new game, the exit and a heartbeat every 10
seconds.

## What it touches in the game

- **xNVSE interfaces:** two, asked for by number through `QueryInterface`: the console interface
  (1; `RunScriptLine2`, version 3 or later) and the messaging interface (2; one listener for
  xNVSE's own messages: game loop, data loaded, load started and finished, new game, exit). They
  are described in [xnvse-capture.md](../../../docs/spec-notes/xnvse-capture.md), section 2. It
  declines to load in the editor.
- **Memory:** it reads and writes nothing of the game's by address. There is no address in it,
  and the only pointers it follows are those xNVSE hands it.
- **Hooks:** none, and it patches no code. The listener is xNVSE's own way to call a plugin.
- **The fast timer** is two Windows functions, `NtQueryTimerResolution` and
  `NtSetTimerResolution`, looked up by name in Windows' own `ntdll.dll`. They act on the
  timer, not on the game's code or data.

## Which version was used where

| Pull request | Version | How we know |
|---|---|---|
| #11159 | plain | the plugin's logs |
| #11162, the original's street lamp and Strip pictures, December 30 and 31, 2026 | fast timer | the plugin's logs for the lamp with its light unchanged (`lamp-nofw`) and for both Strip pictures; for the lamp's light with fade 0, fade 4 and blue inferred: no log of those runs was kept, and our runner's log shows the fast version put in on December 28 and no later change |
| #11162, the original's one Hoover Dam picture, December 28, 2026 | plain | inferred: no log was kept, and the fast version was built later that day |
| #11178 | fast timer | the plugin's logs |

The fast-timer version's log has a line beginning `timer was`; the plain version's has none.
The logs themselves are not here.
