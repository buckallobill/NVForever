# Vanilla placement, forced running and fall damage

[observed] 2026-12-27, Fallout: New Vegas PC 1.4.0.525 (040020D0),
xNVSE 6.4.9, JIP LN NVSE 57.30, JohnnyGuitarNVSE 528, ShowOffNVSE 184,
lStewieAl's Tweaks 1005. Start cell `Goodsprings` (exterior), isolated
copy with the ten official masters listed below in load order.
No DLL, PDB or third-party source consulted.

FalloutNV.esm, DeadMoney.esm, HonestHearts.esm, OldWorldBlues.esm, LonesomeRoad.esm, GunRunnersArsenal.esm, CaravanPack.esm, ClassicPack.esm, MercenaryPack.esm, TribalPack.esm.

## PlaceAtMeHealthPercent (0x11BD)

[documented] [GECK wiki](https://geckwiki.com/index.php?title=PlaceAtMeHealthPercent)
describes injured actors or items, a fraction overriding leveled health,
a count and optional distance and direction.

[observed] The weapon returned 60.00 at 0.4 (count one) and 75.00 at
0.5 (count two). Armour returned 0.00, 50.00 and 150.00 at 0, 0.5 and
1.5. At all three inputs the NPC stayed alive at 35/35 (fraction 1.0000),
including after three callback waits. The type-43 creature read 40/40,
alive at fraction 1.0000 on each immediate read.

[inferred] The item readings imply full health of 150 and 100 respectively.
The armour base query printed zero. The weapon reference IDs advanced by
two, consistent with returning the last of two placements. Only the returned
reference was measured. The type-69 form was identified but never placed
in the capture. The v4 null result used an unresolved base (type zero).

[design] Use the same placement loop, angle and offset rules, notifications
and explosion handling as PlaceAtMe. Keep ordinary item stacking for
PlaceAtMe. Store each conditioned item's fraction before announcing it.
The winning item supplies full health. Leave actor values alone. Accept
scene bases by record type and return null for absent or unrelated forms.
Independent leveled health selection remains unverified.

## GetForceRun (0x10D0) and SetForceRun (0x10D1)

[documented] [Setter](https://geckwiki.com/index.php?title=SetForceRun)
and [getter](https://geckwiki.com/index.php?title=GetForceRun) operate on
the calling actor's forced-run flag.

[observed] Player and NPC each started at 0. Writes of 1, 0 and 2 each
returned 1 and read back as 1, 0 and 1.

[design] Save the flag per reference, default false. Request running at
package gait selection and in player script movement before walk restrictions.
Keep controls and package flags intact. The getter reports the request even
at rest. [hypothesis] Existing trips retain their pace until replanned.

## ResetFallDamageTimer (0x1134)

[documented] The [GECK wiki](https://geckwiki.com/index.php?title=ResetFallDamageTimer)
describes restarting the fall and flags the function as broken.

[observed] Airborne (IsInAir = 1), the call returned 0. Elapsed and remaining
times stayed at 0.2590 and 4.0020 seconds respectively. Landing cost 951.97 HP.
In a separate fall JIP ResetFallTime changed elapsed time from 0.2220 to 0.

[design] Return numeric zero without queuing a physics reset.

## Console replay and captured output

[design] Use `tools/capture/nvse/catalogs/issue10362_vanilla_placement_movement.json`.
Stage each probe alone in a fresh isolated copy with its helper scripts.
Replace the generated startup script `gr_nvseprobe.txt` with that probe's
`script_lines`. The main-loop callback (interval 4) enters Goodsprings.
Discard the session without saving. Placement, flag writes and falls change
session state. Only the output is read-only (`PrintToConsole`).

The original runners used `WriteStringToFile`. These are verbatim lines
from their logs. The replay omits unrelated commands and adds a type-69
placement check (`01_type69`) without a recorded result. Reference IDs,
timing and damage can vary. In v3 the second landing's damage is cumulative
from 10000 HP across both falls.

Probe `placement_run_falls` (`nvseprobe_out.log`)

```text
PROBE|01_bases|actor=000E2F82(type=42) gecko=0003834E(type=69) weap=000E3778(type=40)
PROBE|01_a_0.5|ref=FF001322 pct=1.0000 hp=35.00 baseHp=35.00 dead=0
PROBE|01_b_0.0|ref=FF001323 pct=1.0000 hp=35.00 baseHp=35.00 dead=0
PROBE|01_c_1.5|ref=FF001324 pct=1.0000 hp=35.00 baseHp=35.00 dead=0
PROBE|01_w_0.4_x1|ref=FF001325 cur=60.00 pct=0.0000
PROBE|01_m_0.5_x2|ref=FF001327 cur=75.00 pct=0.0000
PROBE|01_tick3|a_pct=1.0000(hp=35.00,d=0) b_pct=1.0000(hp=35.00,d=0) c_pct=1.0000(hp=35.00,d=0)
PROBE|02_player|init=0(run=1) s1=1->1(run=1) s0=1->0(run=1) s2=1->1(run=1)
PROBE|02_npc|ref=FF001322 init=0(run=0) s1=1->1(run=0) s0=1->0(run=0) s2=1->1(run=0)
PROBE|03_start_t1|z=8282.92 hp=10000.00 ft=4.7150 air=0
PROBE|03_t1_poll|cnt=1 z=9474.46 air=1 ft=4.5540
PROBE|03_t1_poll|cnt=2 z=9462.25 air=1 ft=4.4660
PROBE|03_t1_poll|cnt=3 z=9446.10 air=1 ft=4.3840
PROBE|03_ResetFallDamageTimer|ret=0 ft_before=4.3840 ft_after=4.3840 air=1 z=9446.10
PROBE|03_t1_land|z=8291.55 hp=9063.50 base_hp=10000.00 dmg=936.50 ft=2.8320
PROBE|03_start_t2|z=8282.92 hp=9063.50 ft=2.6360
PROBE|03_t2_poll|cnt=1 z=9478.75 air=1 ft=2.5180
PROBE|03_t2_poll|cnt=2 z=9473.31 air=1 ft=2.4610
PROBE|03_t2_poll|cnt=3 z=9463.93 air=1 ft=2.3940
PROBE|03_ResetFallTime|ret=0 ft_before=2.3940 ft_after=2.3940 air=1 z=9463.93
PROBE|03_t2_land|z=8291.34 hp=8175.56 base_hp=9063.50 dmg=887.94 ft=0.6840
```

Probe `fall_elapsed` (`v3_nvseprobe_out.log`)

```text
PROBE|03v3_t1_start|z=8281.67 fe=0.0000 ft=4.2760 air=0
PROBE|03v3_ResetFallDamageTimer|ret=0 fe=0.2590->0.2590 ft=4.0020->4.0020 air=1
PROBE|03v3_t1_land|hp=9048.03 dmg=951.97 fe=0.0000 ft=2.3020
PROBE|03v3_t2_start|z=8281.67 fe=0.0000 ft=2.1210
PROBE|03v3_ResetFallTime|ret=0 fe=0.2220->0.0000 ft=1.8890->1.8890 air=1
PROBE|03v3_t2_land|hp=8143.43 dmg=1856.57 fe=0.0000 ft=0.2290
```

Probe `armour_health` (`v4_nvseprobe_out.log`)

```text
PROBE|v4_bases|armo1=0000431E(t=24) armo2=0003307F(t=24) crea=00000000(t=0) npc=000E2F82(t=42)
PROBE|v4_armo_0.0|ref=FF00131F objH=0.00 curH=0.00 pct=0.0000
PROBE|v4_armo_0.5|ref=FF001320 objH=0.00 curH=50.00 pct=0.0000
PROBE|v4_armo_1.5|ref=FF001321 objH=0.00 curH=150.00 pct=0.0000
PROBE|v4_crea_0.5|ref=00000000
```

Probe `creature_health` (`v5_nvseprobe_out.log`)

```text
PROBE|v5_crea_count|sz=2235
PROBE|v5_crea_0.5|idx=0 base=0017B587(t=43) ref=FF00131F pct=1.0000 hp=40.00 baseHp=40.00 dead=0
PROBE|v5_crea_0.0|base=0017B587 ref=FF001320 pct=1.0000 hp=40.00 baseHp=40.00 dead=0
PROBE|v5_crea_1.5|base=0017B587 ref=FF001321 pct=1.0000 hp=40.00 baseHp=40.00 dead=0
```
