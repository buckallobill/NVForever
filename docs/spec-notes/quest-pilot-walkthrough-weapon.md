# Quest Pilot walkthrough weapon choice

- [observed in NVForever] The #5185 Gun Runners' Arsenal trace shows Pilot
  replacing the walkthrough's equipped challenge weapons on the first
  combat frame.
- [design] A weapon selected by a walkthrough call remains in use while
  equipped, unbroken, and supplied with compatible ammunition if needed.
  Pilot closes to melee reach for a melee weapon.
- [design] When there is no usable walkthrough weapon, Pilot uses its
  existing starting weapon and timed escalation.
- [design] God mode keeps a ranged weapon usable with an empty magazine and
  inventory so ordinary combat can supply its rounds. When the walkthrough
  weapon becomes unusable, fallback escalation starts at that loss. Unequipping
  it between fights also triggers the starting weapon on the next fight without
  god mode, even if the player armed earlier.
- [design] When a melee approach ends without a clear strike in reach, Pilot
  uses the existing unreachable-target fallback.
- [design] Only god mode maintains full condition on equipped items. The
  starting-weapon fallback without god mode does not repair worn armor.
- [design] The melee approach uses the swing's effective reach, including the
  live player Melee Reach multiplier and the player's current capsule radius.
  Its walk radius is capped at 0.8 times that reach. Pilot can swing sooner
  when it has a clear strike within the effective reach.

[design] Pilot uses the melee strike collision layers for its melee line check.
Transparent collision blocks the swing.
