# Reputation in play: crimes, the title box, the Pip-Boy list

The script functions (AddReputation, GetReputationThreshold, …) and their captured rules
are in scripts.md §7.6 and layer5-captures.md §9.3 a. This note is what play adds
(owner's playtest list 5, item 13).

## 1. Sources

- FalloutNV.esm: `REPU` records (name, Pip-Boy picture `ICON`, scale `DATA`), `FACT WMI1`,
  the settings `sRepTitlePosTwoNegThreeDesc`, `sRepPositiveGain` … `sRepNegativeLoss`, the
  sounds `UIRepGood`, `UIRepBad`.
- The owner's screenshots in `C:\fnv-private\Faction Reputation`: the boxes for
  Goodsprings at fame level 2 and the Powder Gangers at infamy level 3, and the Pip-Boy's
  General page in its reputation mode.

## 2. What the records and the captures say

- **`AddReputationExact` negative delta & `RemoveReputationExact` clamps** [observed: 2026-11-25, Fallout: New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 (5730) + JohnnyGuitarNVSE 528 + ShowOffNVSE 184, 10 official base masters, GSDocMitchellHouse (0x00103DF9), isolated clean-room staging (read-only PrintToConsole; zero writes to game install or Saves), committed catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`, `w6d8_32_reputation_add_remove_exact_clamps_and_pct`: `PROBE|w6d8_32_reputation_add_remove_exact_clamps_and_pct|step2=2.0 negAdd=-8.0 over=30.0 pctOver=1.0 under=0.0 pctF=2.0 pctI=1.0 th=5,0,0`; no DLL, PDB, or third-party source consulted]: on `RepNVPrimm` (scale `30.0`), `AddReputationExact` with `+200.0` clamps to the scale (`30.0`) and `RemoveReputationExact 500.0` clamps to `0.0`, while `AddReputationExact` with `-10.0` from `2.0` is unclamped below zero (`-8.0`).

- [documented: xEdit wbDefinitionsFNV.pas FACT "Reputation"; observed:
  GoodspringsFaction 00104C6E has WMI1 RepNVGoodsprings 00104C22] A faction names the
  reputation its members count towards.
- [observed: layer5-captures.md §9.3 a; the settings' names, §3 "The box"] Fame and infamy
  each have four levels, at fixed fractions of the reputation's scale; together they give
  one of sixteen titles, each with a one-line description.
- [observed: `fnvtool esm inventory`] The load order holds one of the descriptions as a
  setting, `sRepTitlePosTwoNegThreeDesc` (fame level 2 with infamy level 3), in
  FalloutNV.esm; no title and no other description is a setting, in FalloutNV.esm or the
  DLC masters. The original's other words are not in the data. NVForever shows them as they
  were read off its screen (#10912, screen-strings-observed.md "Reputation titles"; LEGAL.md).
- **Amounts.** Killing Kilborn beside the gate raised NCR infamy by 30 [observed:
  disguises.md]; a murder at Cottonwood Cove took Legion infamy from 0 to 60 [observed:
  observer check 203, victim NVCCLegionary4REF]. **The original adds the 30 once for each of
  the victim's factions that names the reputation** [observed: capture jobs
  `p52i3_alexus_three_9672`, `p52i5_legionary4_two_w_9672`,
  `p52i6_fortveteran_one_w_9672`, 2026-12-24, save nvfairport, Legion infamy 0 before, a
  fresh load each, one kill by `Kill player` of a victim that was not fighting, another
  Legion member seeing the player at that moment; the factions from
  FalloutNV.esm's NPC_ and FACT records, by a one-off script and `fnvtool esm decode`]:

  | Victim | Its factions that name RepNVCaesarsLegion | Infamy |
  |---|---|---|
  | FortLegionaryVeteranRangedCM (0x0012953B) | VCaesarsLegionFaction | 30 |
  | NVCCLegionary4REF (0x001364C0) | that and VCaesarsLegionCCoveFaction | 60 (two runs) |
  | NVLegionaryAlexus (0x001300EE) | that, CaesarsLegionTechMineFaction and CaesarsLegionNelsonFaction | 90 |

  It comes 2.0 s after the kill, not with it, in the first reading in which the witness
  fights; ours comes with the kill. (In the 30 run the witness was a Fort veteran
  whose OnStartCombat script moves a Legion quest on, and a later stage of another sets the
  infamy to 9999: no witness for such a check. The 30 was read before that.)
- **Who has to see a kill** [observed: the same jobs, `p52i4_raider_two_9672`,
  `p52i7_legionary4_long_9672` and `p52i8_one_seen_by_two_9672`]: the victim alone does not
  count. With `GetDetected player` 1 for the victim and nobody else near, the infamy was
  still 0 after 44 s; the same three times with a second Legion member near who did not
  detect the player at the kill, though they fought 2.4 s and saw the player 3.8 to 4.7 s later. It
  was a murder all the same (IsPCAMurderer 1). The witness was of
  the Legion each time: whether a stranger's eyes count is not checked.
- The GECK wiki's Reputation page says nothing on infamy for thefts
  or kills.
  A kill while undetected added none [observed: `w6d8p2_34` below, whose seen half was not
  detected either, so it shows no difference].
- **Goodsprings** (scale 15) [observed 2026-12-26: `p61e_infamy_9672`,
  `p61h_infamy_long_9672`]. A settler killed before another one: 0 infamy with the kill, 15
  after 3.5 s, in the reading in which the witness began to fight. Killed undetected (two
  runs): none in 8 s, karma -50 all the same. **In self-defence** (the victim already
  fighting the player): 2 infamy at once and no more in 8 s with a witness that detected the
  player and fought too (one run), none undetected (two runs), and no karma change. So such a kill is
  not counted as a murder's 30; ours counts it so. Engine: see #9672.
- That a seen theft gives 2 and that being seen decides for a theft too is [hypothesis:
  observer check 9672-infamy-for-thefts-and-kills]: goods placed and given to the faction by
  script were taken with the Steal prompt before a settler and changed neither infamy nor karma in
  45 s [observed: `p61h_infamy_long_9672`], so they do not stand for stolen goods.

- **Boxcars' greetings for a vilified player are for a man only** (#10154) [observed:
  FalloutNV.esm, `fnvtool dialogue lines --quest VNipton --topic GREETING`, and the two
  records' CTDA read by a one-off script]: INFO 0x0015B7C7 and 0x0015B7C8 ask for the
  Powder Gangers' bad level and, both, for a male player (GetIsSex on the target), though
  the second is worded for a woman. 0x0015B7C9 asks for the good level, 0x00134970 for a
  low bad one. So a woman they vilify gets 0x0013AC19, which asks for nothing but him, the
  first time they talk; a man gets 0x0015B7C7 [observed: `fnvtool dialogue talk`, smoke
  `boxcars-vilified-man`, `boxcars-vilified-woman`]. The original
  does the same: with infamy 30 and fame 0 a woman's first line from him is 0x0013AC19 and
  a man's is 0x0015B7C7 [observed: p119_boxcars_first_greeting_female_10154,
  p119_boxcars_first_greeting_male_10154, one run each, the lines known by their
  subtitles]. The man's run came second in one session, with Boxcars already talked to;
  neither enemy line asks about that. 0x0015B7C8 stands after it with the same conditions;
  whether it can ever come is not known.

## 3. What NVForever does

- **Crimes**: any kill of an actor while someone other than the victim sees the player adds
  30 infamy for each of its factions that names a reputation (WMI1), so 60 with one that
  two of them name [observed: §2; #9873]. Whoever sees it counts, of the victim's factions
  or not, save the player's teammates and those that ignore crime (`Game::crime_witnesses`)
  [hypothesis: §2, not checked]. A theft someone saw adds 2 to every reputation the owner
  counts towards, once however many of its factions name it [hypothesis: thefts were not
  measured]. Each goes up to the reputation's scale (`fnv_game::functions::crime_infamy`,
  `Note::Infamy`, one with the whole change for each reputation). Self-defence counts
  [design; the original gave 2, not 30, in the one seen case: §2]: the
  owner's box for infamy level 3 came from killing Powder Gangers. Opening an owned lock,
  trespass and assault change no reputation.
- [design] For a direct kill by a co-op guest, the host checks which NPCs
  detected that guest's stand-in. The same sighting rule feeds infamy, disguise
  checks and murder reactions. The host's planted-explosive history only applies
  to its own player. ITR:OnWitnessed reports the killer and the witness's
  detection of that killer. World hostility and quest attribution remain shared.
  Only host kills use the host's disguise check. With shared standing on, a
  guest's non-defensive kill seen by another member of the victim's armour
  faction suppresses that guest's matching disguise for the usual faction
  crime interval, even if the host wears the same gear. This session-only
  change leaves the reported equipment alone.
  Self-defence uses the victim's hostility to the killer, including the
  killer's disguise and any combat order that covers that player. Murder
  lines address the killer. For a guest kill, only witnesses eligible both
  at the kill and after OnMurder can turn hostile or trigger ITR:OnWitnessed.
  The guest's credit includes only the infamy for this kill, even when a
  callback causes another crime.
- [design] With shared standing on, other players' disguises hold against the
  faction flags of a guest's crime. A guest's kill does not flag the armour
  factions of the disguises. Any other flag that only guests' crimes set gives
  way to a friendly, unflagged armour faction, whatever the order of the actor's
  factions (disguises.md §2 has the order for every other flag). So people who
  did not see the kill leave a disguised player alone and attack the exposed
  guest and anyone without a disguise. The witness still turns on the whole party.
  The host's own crime against that faction, or a script's flag, makes it an
  ordinary flag until it ends. A guest's crime while an ordinary flag is up
  restarts its count and leaves it ordinary. The "only from guests" mark ends with
  the flag and is not saved: after a load the flag counts for everyone for what
  is left of its 0.18 game hours.
- **Who counts towards what** [design: `functions/reputation.rs` `reputations_of`]: a
  faction that owns the goods counts towards its own reputation. A killed actor is a
  reference: the factions it is in now, run-time changes included. Goods owned by an NPC or
  creature name its base form (XOWN), which has no run-time changes: the factions of its
  record, or of its template's with Use Factions, at rank 0 or above. So a script taking a
  placed Chet out of his faction does not change what stealing Chet's goods counts
  towards. Each reputation comes with how many of the factions name it, for a kill.
- **The box** [observed: the screenshots]: when a reputation's title changes the game's
  message box opens (it stops the game as message boxes do, queued with the others),
  titled with the reputation's name; the text is the new title, then its description
  (the setting `sRepTitlePos<n>Neg<m>Desc` where the load order has it, else the
  original's as seen); a Vault Boy face 100 × 100 at the left (the message menu file's icon place); one
  button, the setting `sOk`. The title is the setting `sRepTitlePos<n>Neg<m>` where the
  load order has it (a localized master holds them), else the original's word as seen, in the
  chosen language (`nvf-play` reputation.rs `TITLES`, `DESCRIPTIONS`; the translations are
  NVForever's own, the descriptions are in English only) [observed: all sixteen, #10912].
  The levels' words in those names are `None`, `One`, `Two`, `Three` [observed: the
  translation's `FalloutNV.esm.GMST.json` (Sources below) names all sixteen titles and
  sixteen descriptions so: 31 at FormIDs 000C05 to 000C23, and
  `sRepTitlePosTwoNegThreeDesc` at 16951C, the one FalloutNV.esm itself holds]; that one has no
  fallback of ours, as the game's data always brings it. The face goes by the
  pair, not by which level is higher [observed: `tools/capture/reputation_titles`, the
  open box's icon tile, 2026-12-31] (`glow_message_vaultboy_…`):

  | Fame \ infamy | 0 | 1 | 2 | 3 |
  |---|---|---|---|---|
  | 0 | neutral | in_pain | sad | sad |
  | 1 | neutral | neutral | sad | sad |
  | 2 | very_happy | very_happy | in_pain | in_pain |
  | 3 | very_happy | very_happy | sad | in_pain |

  A pair looks the same whether fame or infamy rose last, and a loss that ends at 0 and 0
  opens the "Neutral" box too [observed: the same job]. `UIRepGood` plays when fame
  reached a new level, else `UIRepBad` [hypothesis: the job could not tell them apart, both
  read as playing for as long as the boxes held the game].
- **Pip-Boy, Stats / General, reputation mode** [observed: the screenshots]: the
  reputations the player has fame or infamy with; beside the list the reputation's
  picture, its title and under it its name.
- Saves keep the titles last shown, so loading shows no box for them.
- Log: `reputation: <name> <old title> -> <new title> (fame <f>, infamy <i>)`;
  `crime: infamy with <name> <before> -> <after>`.

## 4. Not built, and open

- Disguises (faction armour resets fame and infamy to Neutral while worn), the
  NCR/Legion/Freeside resets and the reputation effects on factions' behaviour.
- The corner messages `sRepPositiveGain` … ("Fame Gained!") the game may show for a gain
  that does not change the title: not seen on a screenshot.
- Whether killing a hostile faction member counts in the original when nobody else is
  near (here the victim's own detection counts as seeing).

## Wave 6D-8 Live Observations (2026-11-25)

- **Invalid positive reputation axes (`2` / `3`)** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8p3_33_reputation_axis_2_and_3`: `PROBE|w6d8p3_33_reputation_axis_2_and_3|get2=2(-99.0) pct2=2(-99.0) th3=2(-99.0) add2=1 addEx2=1 set2=1`]: writers (`AddReputation`, `AddReputationExact`, `SetReputation`) abort on out-of-range positive axis `2` (`add2=1 addEx2=1 set2=1`), while readers (`GetReputation`, `GetReputationPct`, `GetReputationThreshold`) do not abort (`get2=2 pct2=2 th3=2`).
- **Seen vs unseen kill infamy baseline** [observed 2026-11-25, Fallout: New Vegas 1.4.0.525 (`040020D0`) + `xNVSE 6.4.9` + `JIP LN NVSE 57.30 (5730)` + `JohnnyGuitarNVSE 528`, 10 official base masters, `GSDocMitchellHouse` (`0x00103DF9`), isolated clean-room staging (read-only `PrintToConsole`; zero writes to game install or Saves), catalog `tools/capture/nvse/catalogs/wave6d8_ai_crime_followers_pickpocket.json`; no DLL, PDB, or third-party source consulted, probe `w6d8p2_34_seen_vs_unseen_kill_infamy`: `PROBE|w6d8p2_34_seen_vs_unseen_kill_infamy|detU=0 dInfU=0.0 detS=0 dInfS=0.0`]: killing an actor while undetected (`detU=0`) adds `0.0` infamy (`dInfU=0.0`).

## Sources

- **The setting names' list** (the levels' words above): `Strings/FalloutNV.esm.GMST.json`
  of a Brazilian Portuguese translation in String Distributor (NVSD) string files. Its
  strings are the Brazilian community translation by TheDoctorDev and DarkVinniK9
  (Nexus Mods, Fallout: New Vegas mod 96075,
  <https://www.nexusmods.com/newvegas/mods/96075>, page dated 2026-01-29), as ported to
  NVSD in mod 100423 (<https://www.nexusmods.com/newvegas/mods/100423>), file version 5,
  downloaded 2026-12-10. Read on 2026-12-12 with Python 3's standard `json` module,
  keeping only each entry's `EDID` and `FORMID`. None of its text is used by NVForever or
  copied here (LEGAL.md).
