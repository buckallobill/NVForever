# Does an armed companion pick up a better weapon, or ammunition from bodies?

Priority: P2
Needs: a save with Raul or another companion with a gun hired; xNVSE for `GetItemCount` and `GetEquippedObject` once a second; unattended if the fights can be staged by script
Spec: #10132; docs/design/combat-ai.md §22

NVForever now: in a fight every NPC, a companion too, goes for a weapon within 1,024 units that ranks at least 1.25 times above the one it holds, on the ground or on a body, and copies the ammunition for it from where it lies; nothing is picked up outside a fight [design: owner request 2026-10-25, which made no exception for companions]. The original has an item search during combat in which an actor may go for a better weapon [documented: GECK wiki, SetNoWeaponSearch]. No page says whether companions run it, whether it looks at bodies, or whether it takes ammunition, and no text in FalloutNV.esm speaks of it [observed: the plugin's messages, loading screens and perks, searched 2026-12-30].

In the original, on open ground, with an enemy that lives long (a script may keep its health up) and stays more than 1,000 units off:

1. The companion holds its own gun, with ammunition. Put a clearly better gun that it can use, with ammunition for it, on the ground 300 units from it, then start the fight. Does it walk over and take the gun, and when? Three tries of 60 seconds.
2. The same with the better gun and its ammunition on a dead body in place of the ground.
3. The same with only ammunition for its own gun on the body, once with plenty in its pack and once with none.
4. Steps 1 and 2 with no enemy, for 60 seconds.
5. Steps 1 and 2 with the companion's weapons all taken away.
6. Steps 1 and 2 with an ordinary NPC of the same combat style in the companion's place, to see whether companions differ.

Report for each try: the weapon in hand and the count of each gun and each ammunition once a second, for the actor and for the body, and whether the ammunition left the body or was copied.
