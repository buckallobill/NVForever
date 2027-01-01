# NPC hits on a guest

[design] Send the poison already spent on the host's weapon in the existing
hit field. The guest checks the poison and weapon before applying the dose.
An otherwise valid guest hit with an unresolved weapon keeps its damage and
loses its ammunition effects.

[design] Locate an NPC blow and a shot without a posed part on the guest's
hit volume using the local player's capsule bands and human body data
([combat rules §12](combat-rules.md)). Keep a known shot part. The shot gets
the same location multiplier as a local shot. Melee health damage still
uses the existing location setting. For NPC headshots the guest applies
armour before the head multiplier, as in `fnv-combat` `damage::hit`. The
guest reduces direct NPC limb damage by the share stopped by its armour.
The packet lacks the original damage before ammunition modifiers.
