# Armor on a hit another player's game relays

Which comes off first, Damage Resistance (DR) or Damage Threshold (DT), when a non-player character
run by the host hits a co-op guest (#10893). This is a check of NVForever, not a measurement of the original.
It shows that a relayed shot takes DR first, as
[damage-armour.md](../../../docs/spec-notes/damage-armour.md) §2 says, and that a relayed blast takes DT first,
which is a choice of ours (`[design]`).

| File | What it is |
|---|---|
| `layer/` | script files that set the guest's Health, armor and DR. The prefix `gl_` runs only when a save is loaded, so only in player 2's game |
| `check.py` | reads player 2's log and prints each hit beside both orders |
| `counts/split-screen.txt` | what it printed for the run below |

## The run

December 30, 2026, 1:27 to 1:32 PM US Eastern, NVForever at 11bb7890c, one Windows 11 PC, the game's
own files and no mods, WastelandNV cell 9,-29 at 12:00. Split screen starts a second game process, which joins
over the PC's own network address as an ordinary guest. A network between two PCs was not tested.

Player 1 starts a new game and can't be hurt. An NCR trooper placed in player 1's game shoots player 2
with a 10mm Pistol, waits while DR changes, shoots again, then fires a Grenade Rifle. Player 2 picks a
character on its load page, and that load runs the layer: 50,000 Health, leather armor, DR 0; after 90 s DR 30 and
fresh armor; after 135 s fresh armor again.

PowerShell, with `$E` the game, `$D` the Data folder and `$H` a new, empty folder:

```
$env:NVFOREVER_HOME = $H
$env:NVF_REPORTS = "0"
$env:NVF_PLAY_TEST_MUTE = "1"
$env:NVF_PLAY_TEST_SCRIPT_MENUS = "0.3"
$env:NVF_PLAY_AIDS_FROM_SCRIPTS = "1"
$env:NVF_PLAY_TEST_GOD = "1"
$env:NVF_PLAY_TEST_CONSOLE = "1:killall;1.5:close"
$env:NVF_PLAY_TEST_SCRIPT = "3:call:player:PlaceAtMe:NCRTrooperCM:1,3.5:call:0xFF000000:SetRestrained:1,85:moveto:0xFF000000:0xFF000001:0:700:0,85.5:call:0xFF000000:RemoveAllItems,86:call:0xFF000000:AddItem:Weap10mmPistol:1,86.2:call:0xFF000000:AddItem:Ammo10mm:500,86.5:call:0xFF000000:EquipItem:Weap10mmPistol,87:call:0xFF000000:SetRestrained:0,87.5:combat:0xFF000000:0xFF000001,108:call:0xFF000000:SetRestrained:1,140:call:0xFF000000:SetRestrained:0,140.5:combat:0xFF000000:0xFF000001,162:call:0xFF000000:SetRestrained:1,163:call:0xFF000000:RemoveAllItems,163.5:call:0xFF000000:AddItem:WeapPreordGrenadeRifle:1,163.7:call:0xFF000000:AddItem:Ammo40mmGrenade:100,164:call:0xFF000000:EquipItem:WeapPreordGrenadeRifle,182:moveto:0xFF000000:0xFF000001:0:1000:0,183:call:0xFF000000:SetRestrained:0,183.5:combat:0xFF000000:0xFF000001"
$env:NVF_SPLIT_TEST_P2_GOD = "0"
$env:NVF_SPLIT_TEST_P2_PAUSE_MENU = "12:pick"
& $E --play --cell 9,-29 --data $D --hour 12 --no-voice --no-messages --mod-layer tools\capture\coop_dr_dt\layer --split --run-seconds 260
python tools/capture/coop_dr_dt/check.py <player 2's newest log, in $H\split\p2-home\logs>
```

The program was built with `NVF_CHANNEL=nightly`. Such a build lists `saves\Nightly`, but player 2's ready-made
characters were in `saves`, so they were copied over by hand before the load page opened.

## What came out

| Hit on player 2 | Sent by the host | Lost | DR first | DT first |
|---|---|---|---|---|
| 10mm Pistol, DR 0, 30 shots | 16.1, 32.1 or 38.1 | 6.0 less than sent, each time | | |
| 10mm Pistol, DR 30, 40 shots | 16.1 | 5.2 | 5.27 | 7.07 |
| 10mm Pistol, DR 30, 1 shot | 38.1 | 20.6 | 20.67 | 22.47 |
| Grenade Rifle's blast, DR 30 | 95.9 | 62.9 | 61.13 | 62.93 |
| | 74.1 | 47.7 | 45.87 | 47.67 |
| | 55.9 | 34.9 | 33.13 | 34.93 |

The log rounds to a tenth, so a loss counts as a fit within 0.2. After the third grenade the trooper went on with
its fists: `check.py` lists those 12 blows as shots of 1.2. They are too small to tell the orders apart.
Two earlier setups set the guest's armor before it picked a character. The game starts again on that
pick and drops such settings, so those runs showed nothing.
