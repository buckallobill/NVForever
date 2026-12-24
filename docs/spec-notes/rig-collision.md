# Collision on owned rigs

[design] A world host with world.collide can replace or clear a bounded set of root or joint primitives on a rig it owns. Sample the same post-IK frame used by the mesh. The rig drives the bodies. Static geometry cannot displace a kinematic rig.

[design] Filter character sweeps per rig and actor, including active attachments. Replicate resolved shapes and exclusions without sharing mod handles. Missing samples, explicit release, owner retirement and lost host snapshots must leave no solid ghost.
