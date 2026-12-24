# Whose kill is it when a car burns down and explodes?

Priority: P2 (a rule met often).
Needs: original Fallout: New Vegas and a person at the keyboard.
Spec: #5574, [combat rules, explosives and destructible objects](../../spec-notes/combat-rules.md#11-explosives-and-destructible-objects-step-c7).

NVForever gives the blast of a car that burns down to whoever's hit set it burning, with
that hit's weapon [hypothesis]. Players report that people nearby turn on the shooter, and
disagree on whether the kills give XP.

Stand a neutral NPC with little health beside an isolated Car01, from a save. Shoot the car
once, so that it burns, then stop and wait for the explosion. Note the time between the shot
and the explosion, whether the NPC's death gives XP, what `GetKiller` says of the body, and
whether its friends turn on the player. Control: the same with one missile, which reaches
the exploding stage at once. Then the same with a gas cloud (`TrapGasFire01`) set off by a
shot through it. Record the game version, the load order and the references used.
