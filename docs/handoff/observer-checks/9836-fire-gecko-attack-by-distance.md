# Which attack does a fire gecko use, by its distance from the player?

Priority: P2
Needs: a save on open ground (nvfairport), unattended, an add-on; video helps for the
attack drawn.
Spec: #9836; docs/spec-notes/combat-rules.md §10.2, docs/design/combat-ai.md §19.

**Known.** Against a player standing still, `VCrTier4FireGeckoMed` used only its own
attack: 105 hits, most from 200 to 240 units, centre to centre [observed: campaign
`creature_blows`, 2026-12-24]. How far away the fights began is not noted there.

**NVForever now.** It closes in as it breathes fire (`WeapNVFireGeckoFlame`), and uses its
own attack once the player is within the distance it strikes from; with the player a
little beyond that distance it takes up the flame again [hypothesis].

**Steps.** One fire gecko at a time, the player standing:

1. Begin the fight at 300, 600, 1,000 and 2,000 units on open ground.
2. The same with the player where it cannot get to (a roof or a rock), at 300 and 600.
3. The same with the player backing away at a walk and at a run.
4. A fire ant soldier (`VCrTier3FireAntSoldierMed`), begun at 600. Its combat style is
   Ranged Only, so NVForever's never uses its own attack.

**Report.** Each attack: the weapon in use, the distance it began from, whether a flame
was drawn; whether the creature ever stands still at a distance to breathe fire.
