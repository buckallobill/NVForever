# Spec notes: radios

Clean-room description in plain language. Tags: **[documented]** cites a public source,
**[observed]** was measured on the owner's install (FNV 1.4.0.525), **[hypothesis]**
needs verification, **[design]** is our choice where the game's rule is not known.
Counts come from `fnvtool world radio` (fnv.world.radio/1, §7) over FalloutNV.esm alone
unless "ten masters" is said. Sources: the owner's GECK wiki export (pages Radio Stations,
Creating Radio Stations, Radio Tab, Reference, Activator, SetBroadcastState,
GetBroadcastState, StartRadioConversation, SetNPCRadio, PipBoyRadio, PipBoyRadioOff,
ForceRadioStationUpdate, SetRadioToDialogueOnlyMode, GetFormFlag, GetFlagsHigh,
IsRadioRef; 2026-10-09), xEdit's record definitions (schemas `objects.json`,
`placed.json`, `world.json`), the masters' compiled scripts (`fnvtool script decompile`,
read privately; nothing quoted beyond function names and FormIDs).

Code: `fnv_world::radio` (records, placed stations and receivers), `fnv_game::radio`
(receivers switched on, broadcast state, the programme as dialogue), `nvf-play`
`radio.rs` (playback). Related: audio.md (sounds, music), dialogue.md (lines, topics),
voice.md (voice files).

## 1. The pieces

- **A station** is a talking activator (TACT) marked as a radio station; each station is
  its own base object [documented: Radio Stations]. Its placed reference is the
  station's voice: the radio quests' lines are said by it (§3). TACT fields: `VNAM`
  voice type, `INAM` radio template (a SOUN), `SNAM` looping sound [documented: xEdit].
- **A receiver** ("radio") is an activator (ACTI) whose `RNAM` names a station; it plays
  that station "when turned on" [documented: Radio Stations, Activator]. Its own `INAM`
  radio template "appears to not work properly when applied to activators, must be
  applied to Talking Activator" [documented: Activator].
- **A placed station reference** carries `XRDO` "Radio Data": range radius, broadcast
  range type (0 Radius, 1 Everywhere, 2 Worldspace and Linked Interiors, 3 Linked
  Interiors, 4 Current Cell Only), static percentage, exterior position reference
  [documented: xEdit REFR; GECK wiki Reference "Broadcast Range Type" and
  GetRadioBroadcastType].

## 2. Records [observed]

- 87 TACT records, 39 with record-header bit `0x00020000` set; 28 of those also have
  `0x40000000`. Ten masters: 132 TACT, 49 and 38.
  - Bit `0x00020000` is set on every station named by a receiver (Radio New Vegas, Mojave Music Radio, Black Mountain Radio, the
    casino radios, the Tops performers, …) and on FO3 leftovers such as Galaxy News
    Radio; the 48 TACTs without it are terminals, intercoms, speakers and a few named
    "Radio" that no receiver names (`RadioTenpennyTower`, `MoriartysSaloonRadio`,
    `BMRadioReceiver`). It stands for the editor's "Radio Station" box [hypothesis].
  - Bit `0x40000000` is the "Continuous Broadcast" box [hypothesis]: among the 11 radio
    stations without it are those scripts start themselves — `SetBroadcastState 1` on
    Repcon's station, `StartRadioConversation RadioHello` on the NCR emergency radio,
    Hanlon's confession, Lily's grandkids' recording and the three Tops performers
    [observed: the masters' compiled scripts]; the others are the EDE frequency and FO3
    leftovers. Radio New Vegas, Mojave Music Radio, Black Mountain Radio and the casino
    stations have it.
  - Bit `0x10000000` is "Non-Pipboy" [documented: GECK wiki GetFormFlag and GetFlagsHigh,
    the header-flag table "adapted from FNVEdit": bit 28 "Non-Pipboy / Reflected by Auto
    Water"]. It is set on 14 stations: the casino radios (Tops, Ultra-Luxe, Gomorrah),
    the Strip and Goodsprings store radios, the Tops performers, Hanlon's and Lily's
    recordings, EDE's frequency, Repcon's station and two FO3 leftovers; not on Radio New
    Vegas, Mojave Music Radio, Black Mountain Radio, Camp Guardian or the NCR Emergency
    Radio [observed]. The same table names bit 30 (`0x40000000`) only "NavMesh Generation
    - Ground", so Continuous Broadcast stays a hypothesis.
  - 25 of the 39 radio stations lack Non-Pipboy (`radio_stations_on_the_pipboy`); six of
    those are placed: Radio New Vegas, Mojave Music Radio and the NCR Emergency Radio
    (Everywhere), Black Mountain Radio (Radius 50,000, 5 % static), Camp Guardian
    (Radius 5,000, 50 % static, from its exterior position reference) and the FO3
    leftover `FFEU07RadioBeacon` (Radius 3,000, in worldspace `00031E12`) [observed].
- Looping sound (`SNAM`): 10 stations name `OBJRadioStaticLP`
  (`fx\ui\radio\ui_radio_static_lp.wav`, Loop, 18.5 dB): nine FO3 `FFRadioSignal`
  stations (Continuous, no lines) and Hanlon's recording [observed]. A SOUN
  `UIRadioStaticLP` names the same file (Loop, 10.13 dB); `UIRadioSignalFound`,
  `UIRadioSignalLost` and `UIPipBoyStatic` exist too [observed]. No game setting (GMST)
  names radio static [observed: none with "radio" or "static" in its Editor ID].
- Radio templates: 10 TACTs name one (`AMLRadio` min 150, max 1800 units,
  13 dB; `AMLRadioLarge` 20 / 2500, 10.13 dB; `AMLRadioTheTops` 780 / 10000, 13.66 dB;
  `AMLRadioTopsPerformer` 20 / 2500, 2.64 dB). All four name the file
  `fx\xxx_placeholder_silence.wav` and have only the flag Mute When Submerged: they are
  attenuation settings, not sounds. Radio New Vegas and Black Mountain Radio name none.
- 24 receiver bases (ten masters: 39); every `RNAM` points at a TACT base, never at a
  placed reference.
- 220 placed receivers (ten masters: 392), 6 initially disabled (ten masters: 61). By the
  base's script: 134 `VintageRadioStartOnSCRIPT`, 24 `BMVintageRadioBMRScript`, 7
  `VCampGoldLoudspeakerScript`, 1 `GoodspringsRadioScript`, 54 without a script (ten
  masters adds 81 Dead Money speakers with `NVDLC01RadioSpeakerSCRIPT`).
- Placed stations: 43 TACT references (all TACTs). Radio New Vegas and Mojave Music Radio
  sit in the interior `Vault11a` with range Everywhere; Black Mountain Radio has range
  Radius 50,000 with 5 % static; Camp Guardian Radio Radius 5,000 with 50 % static and an
  exterior position reference.

## 3. What a station says [observed]

A station's lines are the Radio-tab lines of its quests [documented: Radio Tab, Radio
Stations: radios "use dialogue from the Radio tab" and start "radio conversations" from
RadioHello as conversations start from HELLO]. Every radio quest of the masters ties its
lines to its station with a quest condition `GetIsID <station>` (for example
`vGSRadioQuest` → `VGSStoreRadio`, `vCountryRadioQuest` → `vCountryRadio`,
`RadioNewVegas` → `RadioNewVegasTA`): the station's placed reference is the speaker the
conditions are run on.

| Station | Quest | Radio lines | With a sound (song) | Voice files |
|---|---|---|---|---|
| RadioNewVegasTA | RadioNewVegas | 216 | 20 | 181 (MaleUniqueMrNewVegas) |
| RadioBlackMountainTA | RadioBlackMountain | 186 | 30 | — |
| vCountryRadio (Mojave Music Radio) | vCountryRadioQuest | 15 | 15 | — |
| vCasinoTopsRadio | TopsRadioQuest | 8 | 8 | 8 |
| vCasinoUltraLuxeRadio | vUltraLuxeRadioQuest | 7 | 7 | 7 |
| vCasinoGomorrahRadio | vGomorrahRadioQuest | 6 | 6 | 6 |
| vNCREmergencyRadioTA | vNCREmergencyRadio | 33 | 0 | 33 |
| RadioNVCampGuardianRadio | vCampGuardianRadio | 8 | 0 | 8 |
| RepconRadioStation | RadioRepconQuest | 3 | 1 | — |

- **Songs** are lines whose response names a sound form (TRDT "Sound"); the sound "will
  play instead of the info's voice file" [documented: Radio Stations]. The 89 such
  responses of the masters' radio quests name SOUN records whose file is an `.mp3` under
  `songs\`; 87 are flagged 2D and Dialogue Sound. 45 distinct song files are named; 43
  exist. The two missing are temporary songs (`MUSNVTempBillyTheKid` in
  `songs\radio\_nv_temp\`, `MUSNVTempBlueMoonStrip` `songs\radionv\temp_bluemoon_strip.mp3`)
  of the one-line quests `vGSRadioQuest` and `StripRadioQuest`, whose stations no placed
  receiver names.
- **Mono files.** For in-world radios the game plays a `_mono` copy of the song beside
  the Pip-Boy's file [documented: Creating Radio Stations: "This mono file will be what is
  played out of speakers and radios in-game"]. All 48 loose MP3s in
  `Data\Sound\songs\radionv\` have a `<name>_mono.ogg` in `Fallout - Sound.bsa`
  [observed].
- **DJ lines** have no sound and are voice files in the station's voice type (Mr. New
  Vegas: `sound\voice\falloutnv.esm\maleuniquemrnewvegas\radionewvegas_…`).
- "Radio Infos can only have a single response" [documented: Creating Radio Stations];
  the masters' radio lines have one response each [observed].

## 4. Receivers on and off

- `VintageRadioStartOnSCRIPT` (134 receivers): OnLoad, once (a variable `init`), the
  reference activates itself; OnActivate passes the activation on (`Activate`)
  [observed: decompiled]. `BMVintageRadioBMRScript` and `VCampGoldLoudspeakerScript` do
  the same with `doonce`. So a receiver is off until activated, a default activation
  switches it [hypothesis: from these scripts' names and shape; the default action of a
  receiver is not described in the wiki], and these scripts make their radios "start on".
  Receivers without a script (the jukeboxes `JukeBoxDirty01`, `NewVegasRadio`, …) stay
  silent until the player switches them on [hypothesis]; the player's own activation
  counts as a switch as a script's does (`Game::default_activation_by_hand`) [design].
- `GoodspringsRadioScript` (the Prospector Saloon's radio `00109087`): OnLoad calls
  `SetDestroyed 1` unless the player knows about the radio; OnActivate by the player
  shows a message unless fixed; fixing it sets `bfixed` and activates it [observed:
  decompiled; layer5-captures.md §8.3 d]. A destroyed receiver is silent [hypothesis].
- Five receiver bases have neither a script nor a name (FULL): the three Tops performers'
  speakers (`marker_audio.nif`, one placed each), `vCasinoGomorrahSpeaker02` and the FO3
  `JukeBoxCleanVault101` [observed]. The player cannot activate an unnamed activator and
  no script activates them, yet the Tops performers' broadcasts (§5) can only be heard
  through them: they start switched on [hypothesis].
- **Saves** (#8284): a save keeps which receivers are switched on
  (`GameSnapshot::radios_switched`) [design]. The start-on scripts switch theirs on once
  and keep that they ran in a script variable, which a save has always kept, so without
  the receivers' own state every radio, casino and Strip speaker of that kind fell silent
  for good at the first load. A save from before that state (and a converted `.fos`)
  does not say: a receiver whose script calls Activate in its OnLoad block and has a
  variable set counts as switched on, any other as never switched; what the player
  switched by hand is not known there [design]. Not mended in such saves: receivers whose
  script switches them outside OnLoad (Dead Money's collar speakers, in GameMode).
- In the Prospector Saloon both receivers play Mojave Music Radio: the jukebox
  `00107D73` (`JukeBoxDirtyNVCountry`, StartOn script) and the broken radio.

## 5. The programme

- **Broadcast state**: on or off per station; the default is the base's Continuous
  Broadcast box; `SetBroadcastState 0` stops continuous broadcast ("the station will play
  static except when playing scripted conversations"), `1` starts it ("the station will
  generate and play radio conversations one after another") [documented:
  SetBroadcastState, Radio Stations]. `StartRadioConversation [topic]` interrupts a
  broadcasting station with one conversation and returns to the loop, or plays one
  conversation on a silent station [documented]. `GetBroadcastState` reads the same
  state, so a station never set reads its Continuous Broadcast flag.
- **Who starts conversations** [observed: the masters' compiled scripts]: 13 scripts make
  16 StartRadioConversation calls, all but two naming RadioHello: the Tops show script
  (Bruce Isaac, the Rad Pack, the Lonesome Drifter by game hour, each station then set
  to 0 by the performer's OnHit, OnStartCombat and OnDeath), Hanlon's trigger (after
  `SetTalkingActivatorActor` names Hanlon), Lily's quest (with `SetNPCRadio 1` on Lily),
  the NCR Emergency Radio's quest every ten seconds counted from the end of its last
  line, Repcon's launch (with `SetBroadcastState 1` and the Pip-Boy tuned to it), a
  Black Mountain line's begin script (`RadioBMDontTakeMyRaul`, the station set to 0
  first) and an FO3 beacon script with no topic.
- **Conversation rules we use** (`fnv_game::radio`, `nvf-play` `radio.rs`): from the
  topic named (else RadioHello), the line the station can say now; then the links as
  in the programme; the conversation ends at a line that links nowhere [hypothesis;
  RadioGoodbye is "used to end a chain of radio links" [documented: Radio Tab]]. It
  starts at once, heard or not: the first line's begin script runs [observed: the NCR
  Emergency Radio with the Pip-Boy off, a script's call and four of its quest's own]. It
  interrupts the line on the air, whose end script then does not run [design].
- **It goes on only if somebody listens, and while the station is enabled** (#10955) [observed:
  `tools/capture/radio_conversations`, 2026-12-31, and the runs on the issue, 2026-12-30]:

  | What happened | The conversation |
  |---|---|
  | called with nothing playing the station | stops at its first line. Hanlon's station, in its own cell with him there and its speaker gone: his last line had not come 292 s after the call (the Outcast signal: 0 of 3) |
  | heard on a radio in the world, the Pip-Boy off | goes on to its end: the same with the speaker back, the last line 106 s after a new call |
  | heard on the Pip-Boy | goes on to its end (the Outcast signal, 5 of 5; Hanlon's, during a second call) |
  | called unheard, the Pip-Boy tuned to it afterwards | does not go on without a new call (the Outcast signal, 0 of 4) |
  | heard beside the speaker, the player gone to Goodsprings 16 s after the first reading | stops: Hanlon's last line had not come 235 s after the player arrived there (one run, `radioleft`) |
  | the station disabled 3 s into the first line | stops (the Outcast signal, 0 of 2); the Pip-Boy's radio turns off at once |

  So ours drops a conversation when its station is disabled, or when nobody has listened
  since the call: the line on the air ends without its end script, no line follows, and the next
  call is taken at once. Heard is what plays here (a radio of the world within its reach,
  an actor's, the Pip-Boy), also with the volume at 0; for a co-op guest what its game
  plays, and its Pip-Boy's station also with its sound off [design]. Left out: a guest
  without sound output beside a radio of the world does not count, as its game does not
  look at those radios then. With no sound output at all, and at the poker table, every station counts as
  heard, so that no quest waits for good [design]. A conversation that was heard and whose last
  listener leaves goes on to its end [design: other than the original, which stops (the
  table). Hanlon's trigger asks once and locks his door, and only a late line's script moves
  the quest on: whoever walks out in between would be left without its end].
- **End scripts of a station's lines** never ran in these runs, also when the line was
  heard to its end: neither the NCR lines' (flagged Run Immediately) nor those of Hanlon's
  lines before the last (not flagged; the last one was reached) [observed: the same jobs]. Ours runs them [open: a
  question of its own, not changed here].
- **Calls that are not taken**. A call while the station is still saying a conversation's
  line is not taken [design: the NCR quest asks every ten seconds and its first line
  lasts 12 s]. Nor is a call on a station whose every transmitter is disabled, and it is
  not kept for later: none of its lines' result scripts run (#10215) [observed: #10955,
  0 of 4 while disabled, 0 of 4 once enabled and tuned with no new call]. Before,
  Anchorage's Outcast signal, placed Initially Disabled, talked within a minute of a new TTW game and its last line started
  Aiding the Outcasts [observed: NVForever's log, #10215]. Not changed: the continuous
  programme of a disabled station heard from a receiver (§8). After a conversation a
  broadcasting station starts again from RadioHello, a silent one falls silent [documented: "return to generating looping broadcasts as before"].
  A station that stops broadcasting finishes the line it is saying [design: some lines
  stop their own station in their begin script].
- Checked headless (`radio_data.rs`): with `vNCREmergencyRadio` running, twelve
  conversations of the NCR Emergency Radio are one line each, ten different lines, all
  its quest's; that station does not broadcast, Radio New Vegas does.
- **Order** [observed: the masters' lines]:
  - Mojave Music Radio: 15 RadioHello lines, all Random and Run Immediately, each a song;
    three conditions `GetQuestVariable vCountryRadioQuest <slot> != <song number>` over
    three slots, and a begin script that shifts the slots and stores the song: a song
    does not come back while it is one of the last three played.
  - Radio New Vegas: RadioHello (15 lines) → RNVNewsIntro → RNVNewsStory / Story2 /
    Story3 / DamStory / Transition → RNVNewsPost → RNVMusicIntroGeneric or
    RNVMusicIntroSpecific → RNVMusic (20 songs, each linking to RNVMusic again and
    conditioned on a counter below 3). Lines link on by their Link To topics (TCLT);
    RNVNewsPost links to both music intros.
- **Rules we use** (`fnv_game::radio`):
  - The station's placed reference says lines like an actor, with the player as the
    listener: within a topic the dialogue rule of dialogue.md §4 picks the line
    (quest priority, stored order, Random pools, Say Once per speaker), and the line's
    begin and end result scripts run with the station as their reference [hypothesis:
    the documented "like normal dialogue conversations"]. A line's fixed speaker (ANAM)
    does not keep the station from saying it; it names whose voice the line is in
    [documented: SetNPCRadio: a line an actor-radio is not the speaker of "plays with a
    filter effect to indicate it's not him"; observed: Black Mountain Radio's segment
    lines name Tabitha or Raul Tejada, so before this rule the station never got past
    RadioHello].
  - Black Mountain Radio [observed: its lines]: RadioHello lines are songs (Random, a
    begin script keeping the last three) listing segments 01–11 and 13 as choices; a
    segment is one topic whose lines a quest variable walks through (each line's begin
    script moves it on), each listing the same topic again, the last listing RadioHello;
    RadioBMMusic lines name all segments in their Link From and are gated by another
    variable.
  - The programme starts with RadioHello [documented]. After a line, of the topics it
    leads to (its Link To topics, and the topics whose lines name its topic in their
    Link From, answered by such a line, dialogue.md §3.5), those with a line the station
    can say now; one of them at random
    [hypothesis: how the game chooses among several links is not documented; taking the
    first would never play RNVMusicIntroSpecific]. With none (RNVMusic after three songs,
    a line without links), back to RadioHello [hypothesis].
  - Half a second of silence between two lines [design]. A station's first line plays from
    its beginning when the station is first heard; until 2026-12-26 it began a second in.
  - Checked headless (`crates/fnv-game/tests/radio_data.rs`, with game data): Mojave
    Music Radio plays 30 songs with no repeat within three; Radio New Vegas comes round
    news → intro → one to three songs → RadioHello again; Black Mountain Radio
    alternates songs with whole segments (eight or more in 120 lines, each line once,
    each ending with its line back to RadioHello), RadioBMSegment12 among them.

- **Elijah's station never gets to its ending lines** (#9766; NVDLC01RadioStationElijah,
  quest NVDLC01RadioElijah 0x0100F2BB):
  - Its RadioHello lines are the same signal sound with different links, stored in this
    order [observed: `fnvtool esm decode`, DeadMoney.esm]: 0x01010934 to the first act
    while NVDLC01MQ01d (0x01013C69) is not completed; two for the
    later acts; 0x0101212C to the lines after his trapping (topic 0x01011B12) when
    NVDLC01MQ03 is completed.
  - No other script of DeadMoney.esm, line, stage or package script included, names
    NVDLC01MQ01d [observed: `fnvtool script decompile` over FalloutNV.esm and
    DeadMoney.esm: only its own stages 10 and 100]. So it is never completed in play, the
    first line always passes, and the first in stored order wins.
  - The original does so too [observed: capture `o50x_elijah_end_var_9766`, 2026-12-23, a
    player's save with Dead Money finished: MQ02 and MQ03 completed, MQ01d not, Elijah not
    dead]. `bEndBreathing`, which only the ending's last lines set to 1, stayed 0 through
    six tunings of 40 samples each (30 frames apart). After `CompleteQuest` on MQ01d by
    console it was 1 by the seventh sample of the first tuning; in `o50r` it read 1
    from the first look after the same command. Which line sounds was not read: the
    extender's track functions return nothing for voice lines.
  - NVForever picks 0x01010934 as well, so it matches. Playing the ending would be a fix
    of the original's data, not of the engine.

## 6. Playback (`nvforever --play`, `nvf-play` `radio.rs`)

- A receiver plays while it is on (§4), enabled, not destroyed, its station has a
  placed reference, and the player is within the template's maximum distance of it. It
  plays the station's line on the air; while the station is quiet (not broadcasting,
  in no conversation) it plays the station's looping sound when the station has one
  [hypothesis: SetBroadcastState 0, "the station will play static except when playing
  scripted conversations" [documented]; Hanlon's speakers play `OBJRadioStaticLP`
  until his confession], else nothing. A receiver does not need its station's placed
  reference to be enabled [design: Radio New Vegas's is enabled only when the opening
  ends].
- **Actors made radios** (`SetNPCRadio`, §9): the actor plays like a receiver at its
  current position, heard by the station's template, while it is enabled and in the
  player's cell or worldspace. The filter on lines the actor is not the speaker of
  [documented: SetNPCRadio] is not built.
- A dead actor made a radio is silent (#8292) [hypothesis: the original not checked].
  The Enclave eyebots (`CrEyebotEnclave`, Fallout3.esm/TTW) broadcast through an
  ability whose effect script `EnclaveBroadcastEffectSCRIPT` runs `SetNPCRadio 1
  RadioEnclaveREF` on ScriptEffectStart when `GetDead == 0`, and `SetNPCRadio 0` only
  on ScriptEffectFinish [observed: fnvtool]. A death does not end an ability here, so
  the station would play on from the corpse; the engine skips dead actors instead, and
  keeps the actor's station, so one brought back plays again.
- One programme per station, shared by its receivers; it starts when one of its
  receivers is first heard and runs on from then, heard or not [design]. A receiver that
  starts while a line is under way joins at the point reached (the file is sought to it)
  [design].
- File: a song's `_mono.ogg` when the archives have it, else the file the SOUN names; a
  DJ line's voice file in the voice type of the line's fixed speaker when it names one
  (Tabitha's `CreatureUniqueTabitha` for her Black Mountain lines; the station has no
  voice type), else the station's [observed: `fnvtool voice line`]; a line with neither lasts its
  fitted text length in silence. Length from the Ogg headers (voice.md §5).
- MP3 length [design, #10087]. After the Ogg and WAV header check, open a
  `.mp3` (case insensitive) as non-seekable for the length check alone. Use a
  nonzero duration from the decoder. Count decoded samples if it has none, if
  the file is too small to last that long (more than one second for each 1,000
  bytes), or for any other extension. This keeps playback seekable and leaves
  the path cache and the choice of mono sidecar alone.
  [documented: [Rodio 0.22.2](https://docs.rs/rodio/0.22.2/src/rodio/decoder/symphonia.rs.html#107-112)
  uses the time base and frame count. The
  [builder](https://docs.rs/rodio/0.22.2/src/rodio/decoder/builder.rs.html#192-195)
  turns seeking on when given a byte length.
  [Symphonia 0.5.5](https://docs.rs/symphonia-bundle-mp3/0.5.5/src/symphonia_bundle_mp3/demuxer.rs.html#108-156)
  can read a frame count from Xing, Info or VBRI even without seeking.
  Without a tag it [estimates from early frame sizes](https://docs.rs/symphonia-bundle-mp3/0.5.5/src/symphonia_bundle_mp3/demuxer.rs.html#560-610)
  only on a seekable source. A variable bitrate can skew that estimate.
  Symphonia [subtracts the encoder delay and padding](https://docs.rs/symphonia-bundle-mp3/0.5.5/src/symphonia_bundle_mp3/demuxer.rs.html#120-133)
  from the tag's count without a check, so a count of 0 can wrap round to an
  enormous length. The lowest Layer III bitrate in `header.rs` below is 8 kbit/s,
  or 1,000 bytes a second.]
  [documented: the silent test frames use the MPEG-1 Layer III rates and sizes in
  [header.rs](https://docs.rs/symphonia-bundle-mp3/0.5.5/src/symphonia_bundle_mp3/header.rs.html#110-219),
  the sample and side information lengths in
  [common.rs](https://docs.rs/symphonia-bundle-mp3/0.5.5/src/symphonia_bundle_mp3/common.rs.html#147-190)
  and the tag fields in `demuxer.rs` above, `try_read_info_tag_inner` and `try_read_vbri_tag_inner`.]
- Loudness [design]: the song SOUN's static attenuation (12.33 dB for the RNV songs
  looked at); DJ voice files at full level. By distance: the station's radio template,
  else the receiver's, else 150 / 1800 units (AMLRadio's), as `sfx::distance_gain`
  (full within the minimum, falling as minimum ÷ distance, faded out at the maximum).
  The template's own static attenuation is not applied. Receivers and actors are panned
  as the sound effects are (`crate::sfx::Panned`, audio.md §14.5) [design].
- Play Music off [design: #8455, a player's report; the owner may reverse it]: with the
  settings page's Play Music switch off (`music`, `--no-music`; `nvf-play`
  `music::MusicSettings::play`) a song (a line whose response names a sound form, §3) is
  played at no level by every receiver, actor, the poker table and the Pip-Boy; talk (a
  voice file: DJ lines, news), the stations' loops and static are heard as before
  (`radio::heard_part`). Only the level changes: the programme, the lines' lengths and
  end scripts and the cover the sound gives are as with the switch on, so a song goes on
  unheard, as the place's music does (audio.md), and switching it on in the middle of a
  song is heard from where the station has got to. The switch acts at once, in the
  middle of a song too. Log: `radio: Play Music off: the stations' songs are silent …`
  when it changes, a song begun under it `… (response N, gain 0.000)`, and at the end
  `radio: Play Music off at exit; N songs begun unheard with it off`. Not covered: a
  Code Mod's own station (its stream is not known to be a song).
- Pause: the Esc menu and loading screens hold sounds and programmes, as for placed
  loops (audio.md §7), but for the Pip-Boy radio behind a travel's loading screen (§8).
- No subtitles: a station's talk lines are heard and never subtitled (owner, list 5
  item 27; until then the loudest talk line was subtitled [design]).
- Log: `radio: <station> says <topic> <info>: <file> <seconds> s`, `radio: <receiver>
  tuned to <station> playing <file> [from <s> s]`, `radio: <receiver> (<station>)
  switched on|off`, `radio: <receiver> (<station>) is destroyed: silent`,
  `radio: <station> starts a conversation (StartRadioConversation)`, `… ends its
  conversation[: silent]`, `radio: <station> is disabled: StartRadioConversation not taken`, `pipboy radio: …`, and at the end `radio summary: N receivers
  heard, N songs started, N DJ lines, …; receivers switched N times, N on at exit (N
  more start on)` and `pipboy radio summary: …`.
- Smoke test (CLAUDE.md): the Prospector Saloon with the jukebox switched off at 20 s
  and on again at 28 s. Observed: `00109087 (vCountryRadio) is destroyed: silent`; the
  jukebox switched on by its OnLoad, `vCountryRadio says RadioHello 0x0016B80E:
  sound\songs\radionv\mus_roundhouse_rock_mono.ogg 167.9 s`, off, then on again "from
  20.2 s"; `radio summary: 1 receivers heard, 1 songs started, 0 DJ lines, …; receivers
  switched 3 times, 1 on at exit`. In Boone's room in Novac (`0016CC35`, 90 s) Radio New
  Vegas played nine DJ lines from RadioHello through RNVMusicIntroGeneric and then a
  song.

- Looks: a receiver's model shows whether it is on (the radios' dials light by their
  "Open" sequence, the jukeboxes' idle plays): activators.md §3.

## 7. Tools

`fnvtool world radio <Data> <plugins> --schema schemas/fnv` (fnv.world.radio/1):
`counts` (talking activators and their header flags, placed station references by
range type, receiver bases and placements by script, the stations' lines and song
files, the radio stations on the Pip-Boy), `stations` (flags, `on_pipboy`, voice type,
template, looping sound, placed references with `XRDO` and `broadcasts_from`: the
exterior worldspace and position the range is measured from, the
quests that `GetIsID` them, their lines by topic and file type, receivers),
`receiver_bases` (station, template, script, placements) and `goodsprings_receivers`.
No texts are printed.

## 8. The Pip-Boy radio

- **What it receives**: radio stations without Non-Pipboy (§2) whose placed reference is
  enabled and in range; a script may tune it to any enabled station in range, Non-Pipboy
  or not [documented: PipBoyRadio, a disabled or out-of-range station "cannot be
  selected"; observed: Repcon's launch script tunes the Pip-Boy to its Non-Pipboy
  station]. The list is ordered by the stations' names [design].
- **Range** (`fnv_world::radio::reception`) [documented: GECK wiki Reference, Broadcast
  Range Type]: Everywhere always; Worldspace (and linked interiors) the station's
  worldspace and its connected interiors; Linked Interiors the connected interior cells;
  Current Cell its cell; Radius within the range radius of the station, or of its
  exterior position reference for a station in an interior. Our readings [design]:
  interiors "connected" to a worldspace are those the player walked into from it; doors
  are not followed for Linked Interiors, which is the station's own cell; Current Cell
  outdoors is the 4096-unit square; Radius is measured in three dimensions, from the
  player's last position outdoors while inside; an interior station without an exterior
  position reference is received in its own cell only. At Goodsprings Black Mountain
  Radio is out of range, about 70,000 units from its station [observed: positions in
  `fnvtool world radio`, `broadcasts_from`].
- **A station with several transmitters** (#9937): a station is a base, and more than one
  placed reference of it can broadcast.
  - Galaxy News Radio (Fallout3.esm, TTW) has two of base `06022487`: `06022488` with a
    radius, and `06099360`, range Everywhere, disabled at the start. Putting the relay dish
    in place runs a script (SCPT `0602446F`) that disables the first and enables the
    second; it changes no range and no broadcast state. The add-ons' travel scripts and
    TTW's own travel functions disable or enable both together, so both may be on at once
    [observed: records and scripts of Fallout3.esm and TaleOfTwoWastelands.esm, #9937].
  - Ours: the station is received when any enabled transmitter of it is in range, from the
    one with the least static, so a radius never decides for one that reaches everywhere;
    of equally clear ones the one tuned to stays, else the lowest FormID [design]. The
    Pip-Boy tuned to the station follows it from one transmitter to the other in the middle
    of a line. A script's own tuning names one transmitter and needs that one in range.
  - The station speaks by its lowest enabled transmitter (the lowest when none is), whose
    broadcast state counts and which Say Once remembers [design].
  - Before, only the lowest FormID was looked at: after the swap that one is disabled, so
    the station left the list and a Pip-Boy tuned to it fell silent.
  - Log, when scripts switch one: `radio: <station> broadcasts from <reference> (radius N),
    <reference> (Everywhere) now`, or `from no transmitter`.
- **Static**: "plays static over this percentage of the radius" [documented]. Over that
  outer band the station falls evenly from full to nothing and the `UIRadioStaticLP`
  loop rises from nothing to full [design; hypothesis for the sound, by its name]. A
  tuned station that is quiet (§6) plays that static too [hypothesis].
- **Playback**: at the listener, no falloff, not panned; songs play their own (stereo)
  file, not the `_mono` copy [documented: Creating Radio Stations]; the song's static
  attenuation, DJ lines at full level, as for receivers. The station's programme is the
  one its receivers play (§6).
- **The music** (#3311): while the Pip-Boy plays its station (received here, the
  Radio volume above 0, a line or song of the station tuned heard above zero level now
  or within 8 s; also while the Esc menu has paused it), the place's music and battle
  music are turned down to silence and fade back in, where they have got to, when it
  stops; static alone leaves the music alone, and
  world receivers do not turn the music down. The silence, in fights and the Esc menu
  too, is the original's [observed: p320]; there the place's track then starts again from
  its beginning, and the station goes on in the Esc menu, which pauses ours [observed:
  p320]. The rest [hypothesis: observer check 266; design: the 8 s hold; audio.md §13.2
  item 9]. With Play Music off the Pip-Boy's songs are
  silent (§6), so they do not count as heard here; the music is silent then anyway.
- **Through a loading screen** (#8039): behind the screen of a travel (a door, fast
  travel, a script moving the player, a seamless door's black) the Pip-Boy goes on with
  what it plays, with no gap, while its station is received; where it is not received at
  the destination it falls silent on arrival [hypothesis: a player's memory of the
  original; observer check 8039-pipboy-radio-through-loading-screens]. How it is done
  [design]:
  - The line's or song's own sound is not touched, and the radios' clock runs with it to
    the end of that line, its later responses too, and stops there. Ending a line runs its
    end script and picks the next, and scripts do not run behind a loading screen: both
    wait for it to come down, and the station then goes on after its usual pause with
    nothing skipped or repeated. So a line that ends behind the screen is followed by
    silence until the screen is down (short talk lines on a long load). A conversation a
    script asked for waits the same way.
  - Every other station stands still. Placed radios and actors made radios are held as
    before; one on the Pip-Boy's own station stops instead and joins it again after the
    screen, where it has got to.
  - The Esc menu, a film, a save loading, the return to the main menu and the screen at the
    start of a game hold or end the Pip-Boy radio as before.
  - The place's music stays turned down under it. Other music already went on behind
    loading screens and is unchanged (audio.md §13).
  - In co-op each player's game does this for its own Pip-Boy; nothing is sent.
  - Log: `pipboy radio: <station> goes on through the loading screen`.
  - It always does: no settings row for the old silence (owner decision 2026-12-22, #9633).
- **Controls** [design; there is no Pip-Boy screen yet]: `]` tunes to the next station
  received (off → first → … → last → off), `[` to the previous; not while a script has
  turned the Pip-Boy off (DisablePlayerControls). Turned on without a station it takes
  the last one tuned, else the first received. Out of range it falls silent until the
  station is received again.
- **Scripts** (§9): `PipBoyRadio 0` and `PipBoyRadioOff` turn it off, `PipBoyRadio 1
  [station]` on (to the station given, else the last one), `PipBoyRadio tune <station>`
  only while on [documented: PipBoyRadio notes]. The masters call PipBoyRadio three
  times (Repcon's launch: 1, tune, 0) and PipBoyRadioOff once (before the ending
  slides) [observed].
- **A co-op guest** (#6188, `nvf-play` `coop_audio.rs`, feature 5462) [design]: which
  placed stations are enabled is the host's world's to say. The host sends the references
  of up to 128 enabled transmitters, wherever they stand, on change and every 5 s. A
  guest lists and tunes by that set and by its own position, by the range rules above.
  Other references reach a guest by area, so a station placed in a cell no player enters
  would never be told of otherwise. Until the host has said, or with a host without the
  feature, a guest uses its own world's states as before.
- Test aid `NVF_PLAY_TEST_RADIO` (`nvf-play` `radio.rs`) and smoke test (CLAUDE.md):
  at Goodsprings with Radio New Vegas and the NCR Emergency Radio enabled and its quest
  started, the Pip-Boy steps through Mojave Music Radio, a DLC station and back, then
  is tuned to the NCR Emergency Radio: its quest's StartRadioConversation every ten
  seconds, a 12 s line (subtitled then; no longer, list 5 item 27), one call not taken, static between conversations
  [observed 2026-10-11]. With the ten masters loaded, the DLC stations their scripts
  enable are listed too. Near the edge of Black Mountain Radio's range
  (`--pos=-47300,5300,9000`) its song played at 0.51 of its level under static at 0.49
  [observed].

## 9. Scripts' radio functions (`fnv_game::radio`)

- `SetBroadcastState` / `GetBroadcastState`: one state; unset, the Continuous Broadcast
  flag (§5).
- `StartRadioConversation [topic]`: kept for the engine, which starts it (§5).
- `PipBoyRadio`, `PipBoyRadioOff`: §8.
- `SetNPCRadio [0|1] station`: the masters always give the 0/1 first (six calls, Lily
  and EDE) [observed]; 0 turns the actor's radio off whatever station is named; an actor
  playing a station keeps it until turned off [documented: SetNPCRadio notes].
- `ForceRadioStationUpdate` "forces radio update" [documented]: not called by
  FalloutNV.esm; the DLC scripts call it (2 or 3 calls a run with the ten masters)
  [observed]. The engine looks at every radio each frame, so it is only counted
  [design].
- `SetRadioToDialogueOnlyMode`: not called by the masters' scripts; not built.
- **Bare `GetAvailableRadios` parity** [observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528, 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d9_dialogue_quests_containers_barter.json`, `w6d9_20_radio_broadcast_state_and_station_lists`: `PROBE|w6d9_20_radio_broadcast_state_and_station_lists|isRad(1,0)|bcast(rnv=0->0->0,emg=0)|all=29|avail(pl=1,bare=1)`; no DLL, PDB, or third-party source consulted]: calling `GetAvailableRadios` without an explicit calling reference returns the same Pip-Boy station list as `Player.GetAvailableRadios`.

## 10. Loudness: what the data says

- Songs carry their SOUN's static attenuation (12.33 dB on Radio New Vegas's songs:
  ×0.242); DJ lines are voice files without a sound form, and nothing in the line, the
  voice type or the station sets their level [observed: the TACT and VTYP fields, INFO
  TRDT]. The data does not decide the DJ level; it stays at full [design], for the
  owner's ear.
- The radio templates (AMLRadio 13 dB, AMLRadioLarge 10.13 dB, AMLRadioTheTops
  13.66 dB, AMLRadioTopsPerformer 2.64 dB) carry a static attenuation we do not apply
  (§6); applied, it would lower DJ lines and songs alike from receivers.
- The install's `Fallout_default.ini` [observed]: `fDefaultRadioVolume=0.5000`,
  `fDefaultVoiceVolume=0.6000`, `fDefaultEffectsVolume=1.0000`, `fRadioDialogMute=0.50`,
  `fDBVoiceAttenuationIn2D=2.0`, `iRadioUpdateInterval=250`. What they do is a
  hypothesis (a radio slider at half the effects', the radio lowered to half during
  conversations, 2D voice lines 2 dB down, the radio looked at every 250 ms). None is
  applied: NVForever does not read the game's INIs (install-layout.md).

## 11. Open and not built

- Not built: a Pip-Boy screen (the radio is keys and the log), the filter on SetNPCRadio
  lines, `SetRadioToDialogueOnlyMode`, the signal found / lost sounds, reverb, the INI
  levels of §10.
- Capture questions for the owner: whether a scriptless jukebox starts off and one
  activation switches it on; whether the unnamed Tops speakers start on; whether a quiet
  station's receivers play its looping sound (Hanlon's speakers before his confession);
  how loud a radio is at a distance (the templates' curve and whether their static
  attenuation applies); whether DJ lines and songs are as loud as each other; whether a
  station runs on while no receiver is heard and where a receiver joins; which linked
  topic a station takes when several have lines; the pause between lines; the
  Pip-Boy's order of stations, what it plays out of range and in a static band, and
  whether Black Mountain Radio is received at Goodsprings; what a second
  StartRadioConversation does while a conversation plays.

## 12. Dead Money's collar and its speakers (#8275)

A radio or speaker sets the collar off by its own script, not by the radio's range or its
sound's reach.

- **The range** belongs to the base: 512 units for the radios (`NVDLC01Radio`, the ham
  radios), 768 for the speakers (`NVDLC01SpeakerINV`, `NVDLC01SpeakerINVOff`,
  `NVDLC01SpeakerDest`) [observed: DeadMoney.esm SCPT `01006E8E`]. The player is in range
  while GetDistance from the reference to them is at most that: a distance in three
  dimensions between the two references' positions, the same going in and coming out
  [observed in the original: job `o45o_collar_range_8275`, NVDLC01Suites, 8-unit steps:
  radio `0100A826` in at 508.0 and 512.0, out at 516 and 520; speaker `0100A844` in at
  764.9, out at 768.9; at 400 to the side, 300 up or down is in and 400 is out].
- **The count**: a reference that the player comes in range of adds one to the collar
  quest's `iNumRadii`, and takes it off when they leave its range. While the count is
  above 0 a timer runs, 10 s (15 s with Christine), each gap between beeps 0.9 of the one
  before, and at its end the collar goes off; at 0 the timer starts over. So the beeps get
  faster with time in range, not with nearness [observed: SCPT `01006E92` and the globals'
  values, same job].
- **Ours** gives the same edges on a made-up speaker (`speaker_radius.rs`). The two
  references of the job are measured in game by the smoke test `dead-money-collar-radius`.
- **Moved to another cell in range**: the script runs only while its reference's cell is
  loaded, so a player who is moved away inside a radius stays counted, with no speaker
  near. The original does this too, for a radio that is not persistent and a speaker that
  is [observed in the original: job `p72b_collar_left_in_range_8275`, `coc` between indoor
  cells, 6 of 6; observed in ours for a MoveTo: mq-walkthrough-2026-10-27.md §8]. In one
  run the timer ran out in the other cell and the collar went off there, which put the
  count to 0; back in the first cell, out of range, the radio took its 1 off as well and
  left -1. Without that, the count was right again at the first reading after coming back.
  Not tried: a door with a loading screen [hypothesis: the same], and the Villa outdoors.
