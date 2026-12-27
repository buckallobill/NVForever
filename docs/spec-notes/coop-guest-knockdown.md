# Knockdown Chance on a guest's hit

[design] The host rolls once per qualifying direct blow or pellet on a surviving,
non-immune NPC, using the local rule in [perk entry points §11.1](perk-entry-points.md).
Only the attacking guest's reported perks count for entry 52. The list has IDs
only, so use rank one. Without a list or a known weapon there is no roll.
During condition evaluation use the accepted hit weapon, even after a switch.
The stand-in's inventory and other entry points stay unchanged.

[design] Use the existing hit and perk messages. An otherwise valid hit with
an unresolved weapon keeps its damage and loses its ammunition effects.
