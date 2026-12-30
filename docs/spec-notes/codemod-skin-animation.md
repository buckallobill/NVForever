# Code Mod skin and animation input

- [documented: Khronos glTF 2.0 sections 3.7.3 and 3.11] A skin lists its joints and can supply inverse bind matrices. Joint and weight attributes associate vertices with those joints. Animation channels select target nodes and properties, while samplers supply times, values and an interpolation mode. [Khronos glTF 2.0](https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#skins).
- [design] The loader limits supported attribute combinations, counts and weights. Clip bookkeeping, joint controls, IK limits, ragdoll switches and ownership cleanup are NVForever policy. See [0.3 design](../design/code-mods-0.3.md).
- [design] A rig mesh with exactly one morph target can set `extras.nvfHideAtOne` to boolean `true`. Skip drawing the part only while its initial or mixed weight is exactly 1. Unfolding restores inherited visibility without changing the part's own visibility.
