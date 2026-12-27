# Which karma changes stop at −1000 and +1000, and what does a high-karma player's Speech challenge show?

Priority: P2
Needs: the original with xNVSE, any save, unattended, for step 1;
TTW and a save at the AntAgonizer (quest MS02) for step 2
Spec: #9148, [crime-karma.md](../../spec-notes/crime-karma.md) §4,
[dialogue.md](../../spec-notes/dialogue.md) (percentage speech challenges)

`RewardKarma -500` at −1000 stays at −1000 and `RewardKarmaAlt 500` from 750 gives 1000
[observed: probe `w6d8_29`]. Ours stops every kill, theft, picked pocket, opened lock and
RewardKarma there, and ignores SetActorValue, ModActorValue and ForceActorValue on the player's
Karma, as the original does (#10123).

Answered 2026-12-26 (jobs p61d_reads_resist_karma_addiction and p61f_karma_addiction,
crime-karma.md §4): RewardKarma and kills stop at both limits; SetAV, ForceAV, ModAV, DamageAV and
RestoreAV do nothing to the player's karma, so it cannot be put past a limit that way; a kill
at 1000 shows its corner message all the same (a sound was not checked).

Still open (set the karma with RewardKarma):

1. At karma −998 (`RewardKarma`), steal something that lies in one of the game's own stores,
   unseen (−5). Goods placed and given an owner by script count as no theft [observed:
   p61h_infamy_long_9672].
2. TTW, a character with Speech 100, Charisma 6 and karma 1000: the percentage on the
   AntAgonizer's [Speech] line that asks for retirement. Then the same after
   `RewardKarma -1000`. Also read her `GetAV Responsibility` and
   `GetDisposition player`, and her record's Disposition Base.

Report the karma after step 1 and step 2's
percentages with the values read. Ours for step 2, at her Responsibility 0 and Disposition
Base B with the weapon put away: (B − 20)% × 2 × the difficulty's factor (0.9 to 0.2), so 0%
up to B = 20.
