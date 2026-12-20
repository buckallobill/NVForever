# Extender spells and Hardcore stages

### SetHardcoreStageThreshold and the player stage tick

[observed] On 2026-11-25, the native capture started a fresh game in
`GSDocMitchellHouse` (`0x00103DF9`) with Fallout: New Vegas `1.4.0.525`
(`040020D0`), ten official masters, xNVSE `6.4.9`, JIP LN NVSE `57.30`,
ShowOffNVSE `184`, JohnnyGuitarNVSE `528`, and lStewieAl's Tweaks `1005`
with only `bUseConsoleOutputFile=1` enabled, in isolated read-only staging.
The [threshold probe](../../tools/capture/nvse/catalogs/wave6d7_hardcore_stage_threshold.json)
records the original Hardcore mode, Water1 threshold, tracking status, and
Dehydration. It enables Hardcore, zeros Dehydration, changes Water1 from 200
to 50, reads the new threshold, and sets Dehydration to 60. After four ticks
it checks whether the player has the Dehydration200 stage spell.

For the tracking phase it zeros Dehydration, resets Water1 to 200, calls
`ToggleHardcoreTracking 0`, reads the tracking status, and sets Dehydration
to 250. After another four ticks it checks the same spell, restores the
original settings, clears its temporary variables, and prints this line.

```text
PROBE|w6d7_25_hardcore_stage_threshold_and_tracking_live|thr(200->50,spAt60=1)|trk(0->1,spAt250=1)
```

The probe formats and prints the line with these commands.

```text
string_var sOut = sv_Construct "PROBE|w6d7_25_hardcore_stage_threshold_and_tracking_live|thr(%g->%g,spAt60=%g)|trk(%g->%g,spAt250=%g)" iThr0 iThr1 iSp60 iTrk0 iTrkOff iSpTrkOff
PrintToConsole "%z" sOut
```

[design] NVForever reads valid overrides during the normal player stage
evaluation. Each phase sampled the spell after its four-tick wait.

#### Immediate threshold re-evaluation

[hypothesis] Changing a threshold re-evaluates the player's affected track
synchronously. Other player tracks keep their normal evaluation schedule. The
probe above checks the result after four ticks and formats the output before
passing it to PrintToConsole, so it does not establish same-tick timing.

[design] NVForever's Character Radiation tweak re-evaluates a loaded NPC with
an active radiation stage or a radiation threshold override even at zero
incoming exposure, using the same effective thresholds as the player.
The idle pass runs at most once per game second. It takes placed actors from
an authored-cell index and relocated and created actors from the effect cache's
current-cell buckets. This includes scriptless actors whose authored cells are
unloaded. Threshold changes and actors that leave awareness are picked up on
the next idle pass.

### AddSpellNS return contract

[documented] `schemas/script/functions.json` lists `AddSpellNS` as void.
[observed] The native
[spell-return probe](../../tools/capture/nvse/catalogs/wave6d12_magic_effects_explosions_proj.json)
`w6d12_01_addspell_addspellns_removespell_returns_and_pools` printed
`ns(1,0,is=1,r=1)`. The first two numbers are the results of adding the
spell twice. The last number is the subsequent `RemoveSpell` result.

[design] NVForever adopts the catalogue's void contract so the runtime
agrees with the script interface in the checked-in catalogue. Adding a
valid spell and continuing on a non-spell argument are covered by the
script regression.

```text
PROBE|w6d12_01_addspell_addspellns_removespell_returns_and_pools|add(1,0,is=1)|rem(1,1,is=1)|ns(1,0,is=1,r=1)|hp0(200,200,200)|hp1(200,200,200)|hp2(200,200,200)|bad(m=10,e=10,a=10)
```
