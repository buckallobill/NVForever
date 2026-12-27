# Is a particle system drawn white when its texture is in no archive?

Priority: P3
Needs: a placed or script-shown model whose missing texture only particles use, and the same system with its texture present; a dark place; screenshots
Spec: #9218, [nif.md](../../spec-notes/nif.md) §6 "Missing textures"

NVForever draws the particles as plain white squares, by the system's own colours, alpha and
blending [hypothesis: as the original does effect shapes, `p96a_missing_effect_texture_9218`].

**Not the fireworks again.** All particle systems of the Dead Money fireworks
(`NVDLC01FWEventLoop`) name `FWSpark.dds`, which is in no archive; so do the model's rays,
which are effect shapes and drawn as flat bars. Two runs did not answer the question:

- in the first, the particles could not be told from the rays [observed:
  `p96a_missing_effect_texture_9218`];
- in the second, 130 close pictures through the loop in a completely black room, the rays
  are in every burst and no separate square is in any picture, even with the brightness
  raised six times [observed: `p96b_missing_particle_texture_9218`, 2026-12-27]. Whether
  the systems emitted nothing there, or something that is not drawn, cannot be told.

1. Take another model, whose missing texture only particles use.
2. Control run: the same system with its texture present, from the same place. Its particles
   must be seen, or the next step says nothing.
3. The same with the texture missing. Report whether there are squares where the control had
   particles, their colour, whether their edges are hard and whether they fade; or that
   nothing is there.
