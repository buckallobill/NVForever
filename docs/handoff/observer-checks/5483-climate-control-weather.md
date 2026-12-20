# What does Climate Control report across a transition and an interior visit?

Priority: P1

Needs: Desktop original-game staging with the 10 official masters, xNVSE and
Climate Control NVSE 1.0 in a disposable profile. A person at the keyboard
crosses the load door manually in both directions during an active weather
fade. Start from a save on the exterior side of the door.

Spec: #5483, `docs/spec-notes/ext-small.md` and `docs/spec-notes/ext-version.md`.

[documented: [GECK wiki GetPluginVersion](https://geckwiki.com/index.php/GetPluginVersion)]
The table pairs “Climate Control NVSE” with “ClimateControl” and gives no
version for the row. [Nexus](https://www.nexusmods.com/newvegas/mods/77205)
labels the public release 1.0. No DLL or implementation source was consulted.
The command description already quoted in the spec says “Returns the outgoing
weather.” [GECK wiki GetOutgoingWeather](https://geckwiki.com/index.php?title=GetOutgoingWeather)

NVForever exposes the previously displayed sky form
[design]. The last outgoing weather is still reported after settling
[hypothesis]. The existing cold-start capture describes an interior start
before any exterior visit. The progression of an active exterior transition
through an interior visit needs a separate observation.

1. Record game and plugin versions. Query `IsPluginInstalled "ClimateControl"`,
   `GetPluginVersion "ClimateControl"` and
   `GetCommandOpcode "GetOutgoingWeather"`. Record the exact numeric results.
2. Outside, sample the current and outgoing weather form IDs, current transition
   fraction and game hour before a change, at the start, during the fade and when
   settled. If waiting for a natural fade is impractical, repeat with SetWeather
   on a valid exterior weather and record the setup.
3. Reload the staging save and reproduce the same transition. Enter the interior
   partway through. Sample immediately after crossing the door, after a fixed
   game-time interval inside and on the first sample back outside. Repeat with
   the same elapsed game time spent outdoors as a control. Record the two cell
   IDs, door-crossing times and exact samples.
4. Compare the two returns outdoors for weather identity, transition fraction
   and outgoing form. Preserve the raw console tokens so a pause, advancement,
   reset or weather reselection can be distinguished.
