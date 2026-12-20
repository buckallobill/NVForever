# Down the 9mm Pistol's sights in Leather Armor, Reinforced: what fills the bottom of the view?

Priority: P3
Needs: any save; a person at the keyboard (first person, a pistol down its sights);
screenshots. The console's `player.additem 001264FE 1` and `player.equipitem 001264FE`
give the armour, `player.additem 000E3778 1` the 9mm Pistol.
Spec: #5839, docs/spec-notes/actors.md §1.2.

**NVForever now.** A player reported a brown leather piece filling the bottom middle of the
view under the 9mm Pistol down its sights in this armour (true iron sights on). On
2026-12-10 the same frame in NVForever shows, under the rear sight, the two leather-gloved
hands on the grip (`LeatherArmorGloveR`/`L`, `glover.nif`/`glovel.nif`, which have no
`…1st.nif`), filling the bottom middle of the view; plain Leather Armor (0x00020423), which
wears the same gloves, gives the same frame, and the Vault suit shows its own hands the
same way [observed: smoke frames of fp-sights-reinforced-leather-pads]. No shoulder pad is
drawn, with or without the body in first person [observed].

The armour's model `armor\leatherarmor\m\mark2leather.nif` keeps the right sleeve as body
part 5 of a shape named `Armor:0`, together with both shoulder pads (5000 and 3000) and
seven torso vertices (0) [observed: `fnvtool nif decode`, partitions' bones and extents].
Plain Leather Armor (`outfitm.nif`) names the same sleeve `Arms` and keeps its pads in
`Upperbody`. The reinforced armour's `Arms01:0` is only a collar and a wrist cuff. Since
#5839 the first-person arms draw body part 5 of `Armor:0` alone, as with plain Leather
Armor (`fnv_actor::first_person::limb_in_other_shape`) [hypothesis: the original draws the
sleeve and leaves the pads out; not checked].

**Steps in the original.** Wear Leather Armor, Reinforced, draw the 9mm Pistol in first
person and take a screenshot held at the hip, one down the sights and one looking down at
the hip; then the same with plain Leather Armor (0x00020423) for comparison.

**Report.** Down the sights: what is under the rear sight (the gloved hands? how much of
the view's height do they take?) and whether any shoulder pad or leather above the forearm
shows. Looking down at the hip: whether the right forearm is sleeved in leather up to the
glove. Whether the two armours look alike in each.
