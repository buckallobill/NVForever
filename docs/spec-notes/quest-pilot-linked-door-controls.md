# Quest Pilot controls linked to a door

- [observed in NVForever] In issue #5154, Pilot repeatedly tried the Vault 3
  exterior door in Aba Daba Honeymoon. The door said it was activated elsewhere
  and Pilot could not proceed.
- [observed in the report for #5154] The Vault 3 exterior pod and door are
  reported as a linked control pair, with the pod in an exterior grid cell
  and the door in its worldspace's persistent cell. The stock relationship
  comes from the issue report. The tests here use synthetic records.
- [design] Door recovery also looks for an enabled, scripted activator linked
  back to the door. It uses the door's actual position and the existing
  4,000-unit switch range in the same exterior worldspace and passes the
  control's own cell to the existing approach. Activate parents and scripts
  that directly name the door take precedence.
- [design] Reject disabled activate parents and disabled same-cell switch
  candidates as well as disabled XLKR candidates. Exclude switches whose
  live cell is missing or unindexed before ranking. An eligible linked pod
  can then be chosen in the same attempt as an ineligible activate parent.
- [design] Both immediate use and use after a detour require the switch to be
  in the player's current space, within the activation picker's 150-unit
  three-dimensional reach and visible along an eye-to-switch collision ray.
  The ray ignores triggers and invisible walls, following the picker. A hit on
  the selected switch counts as reachable whether the collider belongs to a
  placed object or to a scripted actor.
- [design] A switch approach uses a 4-unit follower goal radius so the player
  can continue toward the switch when the ordinary radius stops short of reach.
- [design] An explicit linked panel or a panel whose script names the door
  takes precedence over a terminal entry. Otherwise a terminal entry that names
  the door takes precedence over the selected switch. A detour to a switch keeps
  walking until the switch can be activated or the route ends.
  The ordinary walk height tolerance does not complete the detour. At its
  endpoint Pilot resolves the switch's live cell before activation. Immediate
  activation likewise requires a live cell that resolves to a known space.
