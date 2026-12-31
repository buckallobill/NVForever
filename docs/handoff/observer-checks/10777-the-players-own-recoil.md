# What does the player's recoil from a blocked blow do in the original?

Priority: P2
Needs: a person at the keyboard or key input by script; screenshots or video; a person who
blocks (one with a melee weapon and one with fists)
Spec: #10777, [combat-ai.md](../../design/combat-ai.md) §14.3

What NVForever does: an ordinary melee or unarmed blow stopped by a block ends the swing at
its `Hit` key, and the player's recoil clip plays from there to its end. No attack starts and no
block is held for its length and 0.07 to 0.19 s more; the player may walk, turn, sprint and put
the weapon away. A power attack breaks the block without a recoil (the owner's rule of
2026-10-16).

With a one-handed weapon, a two-handed one and fists, on a blocking person, log
`GetAnimAction` and the animation group playing on the player every frame and report:

1. Does every blocked light blow make the player recoil, or a share of them (by weapon,
   skill or chance)?
2. Does the recoil start on the frame of the hit, and does it cut the swing short?
3. How long from the hit until a press of Attack starts the next swing: the whole clip or
   less? Does a press made during the recoil count once it is over?
4. During it, can the player block, walk, sprint, jump, switch or put away the weapon, and
   use a stimpak?
5. Does a blocked power attack recoil too?
6. Does a blow with a held blade (Ripper, Chainsaw, Thermic Lance) recoil?
7. Is there anything a player's blow recoils from besides a melee block: a creature, or a
   person who raises a gun?

**Questions 1, 2, 3 and 5 answered, 4 in part, 2026-12-30** [observed: the original, the player's
own blows; captures `p214fists` (two runs), `p214knife`, `p214bat`].

| | Fists | Knife | Bat |
|---|---|---|---|
| Blocked light blows that recoiled | 77 of 77 | 53 of 53 | 42 of 42 |
| Blocked power blows that recoiled | 7 of 7 | 5 of 5 | 12 of 12 |
| Recoil, s | 1.22-1.25 | 1.19-1.39, mean 1.36 | 1.25 |

- It begins about a frame after the hit. No blow that was not blocked recoiled (47).
- A single press during it is dropped; a button still held makes a power attack about 0.3 s
  after it is over.
- The block stance comes only when it is over; walking back works at once; `EquipItem` by script
  cuts it to 0.16 to 0.30 s.
- **Open**: sprinting, jumping, putting the weapon away and a stimpak during it (4), a held blade
  (6), creatures and people who raise a gun (7).

Earlier, 2026-12-29 [observed: the original], without the player's own blows:

- Capture `p214d_npc_blow_on_blocking_npc_10777`, an NPC's light blows on a blocking NPC.
  Every blocked blow recoiled (knife 10 of 10, bat 3 of 3, fists 3 of 3) and no other did (90
  blows). The recoil showed in the same reading as the hit. The clip ran 1.17 s,
  `GetAnimAction` stayed 8 for 1.375 s (knife) or 1.25 s (bat, fists), and the next swing
  began 1.39 to 1.42 s after the recoil did.
- Capture `p214c_recoil_without_input_10777`, the recoil forced on the player by script: the
  three clips in first and third person, 1.11 to 1.16 s; action 8 for 1.33 to 1.34 s (knife)
  or 1.20 to 1.22 s (bat, fists). Equipping another weapon by script ended it after 0.4 to
  0.86 s and the draw began at once.
