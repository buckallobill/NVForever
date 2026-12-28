# Do an explosion's single puffs and sparks grow with its blast radius?

Priority: P3
Needs: any save outdoors on level ground, unattended; screenshots in slow motion (`sgtm 0.1`)
Spec: #10168, docs/spec-notes/explosion-effects.md §11

Settled: the model is drawn at the record's radius over the distance of the model's
`BlastRadiusNode` from its origin [observed: p95b_explosion_size_in_the_air_10168,
p121a_mini_nuke_size_10168]. NVForever lets everything in the effect grow alike: the
particles' size, start places and speed, the bombs and the soft fade [hypothesis].

1. Two explosions of one model with different radii (`GrenadeFragExplosion` and
   `MineNVPowderChargeExplosion`), close enough to tell single puffs and sparks apart.
   Report whether they are larger too, or only further apart, and whether they fly faster.
2. An explosion whose model has no `BlastRadiusNode`, or whose record has radius 0: is it at
   the model's own size?
