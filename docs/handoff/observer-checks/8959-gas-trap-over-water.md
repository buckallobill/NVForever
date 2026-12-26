# What does a fire gas trap's refracting gas look like over Vault 92's flooded corridor?

Priority: P3
Needs: Fallout 3 (or Tale of Two Wastelands) with a save that can reach Vault 92's reactor room (`Vault92d`, "Reactor Room"); a person at the keyboard; screenshots or a short video
Spec: #8959, [refraction.md](../../spec-notes/refraction.md) §6 "After the water"

`Vault92d` holds four `TrapGasFire01` activators (0x000A3C91 to 0x000A3C94) along the
flooded corridor, 97 units over the water (`WaterTypeVault92`, z 5359)
[observed: Fallout3.esm, issue #8959]. Their model's `RefractGas:0` is a 245-unit blob with
the Refraction and Fire Refraction flags, strength 0.03, fire period 10
[observed: `fnvtool nif decode` of `trapgasfire01.nif`]. NVForever draws it after the
water, from a copy of the frame that holds the water, shifted by the blob's normal tilt ×
0.03 × 0.1 of the screen, the shift scrolling with the normal map once a second
[hypothesis: refraction.md §3 and §6]. Before #8959 it took the water away where it
covered it.

1. Walk the corridor from east to west past the four traps, looking down it, then looking
   back. Screenshot or record a few seconds at each trap, with the camera outside the gas
   and inside it.
2. Shoot a trap so it explodes, and look again at the same spot.

Report:
- whether the gas can be seen at all, and as what: a shimmer of the water and walls behind
  it, a haze, a glow card only (`Plane01`, the additive card in the same model);
- whether the water under and behind the gas keeps its look (reflections, ripples, tint);
- whether the look changes with the camera inside the gas;
- whether anything changes over the water once the trap has exploded.
