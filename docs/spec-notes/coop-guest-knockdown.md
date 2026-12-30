# Knockdown Chance on a guest's hit

[design] The host rolls once per qualifying direct blow or pellet on a surviving,
non-immune NPC, using the local rule in [perk entry points §11.1](perk-entry-points.md).
Only the attacking guest's reported perks count for entry 52. The list has IDs
only, so use rank one. Without a list or a known weapon there is no roll.
During condition evaluation use the accepted hit weapon, even after a switch.
The stand-in's inventory and other entry points stay unchanged.

[design] A successful fall counts for the attacking guest's knockdown
challenges. Send a separate reliable HitCredit for that player, target and
weapon with part 0, zero damage and neither flag set. Ordinary credits use
parts 1 through 6 or u32::MAX for no part. This keeps their layout and values
intact. Older guests treat the extra credit as an empty hit and older hosts
never send it. A further shove while lying earns no second fall.

[design] Use the existing hit and perk messages. The last valid list in a host
update applies to all hits in that batch, including hits received before the
list. An empty list clears the guest's perks.
