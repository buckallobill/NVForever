# Particle effects: add-on nodes and master particle systems

Status 2026-10-21: placed models' own systems are each reference's own and script-enabled
references emit (§7). 2026-10-11: built for the effects of the player's shots (muzzle sparks and smoke,
a missile's trail, the flamer's flame, impact dust and debris) and, since 2026-10-16, for
the systems inside explosion and impact models (§3 `ModelEmitter`), and since 2026-10-20
for models placed in cells (§5: fires, steam, smoke). Code:
`engine/nvf-assets/src/particles.rs` (the reader), `engine/nvforever/src/particles.rs`
(the simulation and drawing). Claim tags as in CLAUDE.md.

## 1. Records and files

- **ADDN** [documented: xEdit ADDN; schemas/fnv/placed.json]: `DATA` node index, `MODL`
  model, `SNAM` sound, `DNAM` master particle system cap. FalloutNV.esm has 37, indices
  0 to 36, each with a model under `meshes\mps\` (one under `meshes\effects\`)
  [observed: `fnvtool combat fx`]. With the add-on plugins 38 are read.
- **`BSValueNode`** [documented: nif.xml: a `NiNode` with a `value` and flags]. In the
  effect models these nodes are named `AddOnNode<n>` and their `value` is `n` [observed:
  `impactballisticdirt01.nif` 4 and 13, `handgunmuzzleflash01.nif` 22 and 5,
  `mlprojectile.nif` 24 three times, `flamerflame01.nif` 36].
  Reading [hypothesis]: the node stands for the ADDN with that node index.
- **The ADDN models** [observed: `fnvtool nif decode` on `mpsgunsparks01.nif`,
  `mpsmisslesmoketrail.nif`, `mpsflamerflame01.nif`, `mpsdirtdust01.nif`,
  `mpssmokemetalburn01.nif`]: a `BSMasterParticleSystem` root (`max_emitter_objects`
  20) over a node tree with one or two `NiParticleSystem`s (`world_space` true), each
  with:
  - a `NiPSysData` whose vertex count is small (8 for the sparks, 480 for the smoke
    trail, 46 and 40 for the flame's two systems) and, in some, sub-texture rectangles
    (16 for the sparks, a 4 × 4 grid; 8 for one flame system);
  - modifiers `NiPSysAgeDeathModifier`, `NiPSysBoxEmitter`, `NiPSysSpawnModifier`,
    `NiPSysGrowFadeModifier`, `BSPSysSimpleColorModifier`, `NiPSysRotationModifier`,
    `NiPSysGravityModifier`, `NiPSysPositionModifier`, `NiPSysBoundUpdateModifier`,
    and in the flame `NiPSysDragModifier` (three, named for the X, Y and Z axes);
  - controllers `BSPSysMultiTargetEmitterCtlr` (a float interpolator: 90 for the
    sparks, 30 for the smoke trail, 22.5 and 60 for the flame; a bool interpolator
    with keys on at 0 and off at the stop time; `max_emitters` 2, 6, 2),
    `NiPSysUpdateCtlr`, and in some `NiPSysModifierActiveCtlr`;
  - its own `NiAlphaProperty` (flags 4109 for sparks and flame: source alpha, one;
    4333 for smoke: source alpha, inverse source alpha) and
    `BSShaderNoLightingProperty` with the texture.
- **Counts that fit** [observed]: the smoke trail's 480 vertices = 30 a second × 2.67 s
  (life span 2.0 plus its variation 1.33 ÷ 2) × 6 emitters.

## 2. Readings [hypothesis unless tagged]

- **Master system.** The particles belong to the system, not to the node that emitted
  them: they live in the world and go on after the node is gone. Each add-on node in
  the world is an emitter of its ADDN's systems while it exists. For: `world_space`,
  the name, and the vertex count above (rate × longest life × `max_emitters`).
- **Capacity.** A system holds at most its data block's vertex count of particles and
  serves at most `max_emitters` emitters at once.
- **Emitter.** The controller's float interpolator is births a second; its bool keys
  say when it is on, repeating after the stop time (cycle type 0 in the controller's
  flags [documented: nif.xml TimeControllerFlags]). A particle starts in the emitter's
  box about the emitter object, thrown `declination` radians off the emitter object's
  +z, `planar_angle` about it, each ± its variation; speed, life and radius are the
  value ± half the variation (radius ± the whole).
  - The emitter object's frame is the add-on node's place times the emitter node's
    place in the ADDN model.
  - For +z as the axis [observed]: the add-on nodes' own z axis points out of the
    barrel in the handgun flash (along the model's +y), forward in the flamer's flame
    (+y), backward behind the missile (−y) and up off the surface in the dirt impact
    (+z), each the way that effect should throw its particles.
- **Gravity** (`force_type` 0): an acceleration of `strength` units/s² along the
  gravity object's `gravity_axis`, in the world's axes whatever way the emitter
  points. For [observed]: the sparks' gravity object is turned so the axis points down
  (strength 360); the flame's is named `Wind…` and points up (900: fire rises); the
  smoke trail's drifts sideways and up (9). `force_type` 1 pulls towards the object.
  The direction does not turn with the effect: the flame's fire rises whichever way the
  flamer points, and turned with it the same pull would drive the fire along or down
  [hypothesis]. Open: a sideways pull in an effect turned about the vertical, and what
  `world_aligned` changes (nif-engine-gap-audit.md, row 23).
- **Drag.** The share `percentage` of the speed along `drag_axis` is lost 30 times a
  second (`DRAG_STEPS_PER_SECOND`). The rate is fitted, not read: the flame is thrown
  at 2,700 units/s with 0.14 on each axis, and at 30 steps a second it travels about
  600 units, near its projectile's range of 640.
  The axis is the drag object's in the file and turns with the effect (rotation only, not
  its scale) [hypothesis: as the bombs' axes and the colliders' do; #10168]. Until
  2026-12-26 it was taken in the world's axes, which only an effect standing turned shows:
  Megaton's cloud, turned with its marker, braked along its width instead of its thin side
  and hardly spread, while the original's grows for 45 s [observed: #10168]. The flame's
  three equal drags brake the same whichever way it points.
- **Grow and fade.** Size goes from `base_scale` to 1 times the radius over
  `grow_time`, and back to `base_scale` over `fade_time` before death.
- **Simple colour.** Three colours over the life: the first until "color 1 end", a
  blend to the second by "color 2 start", the second until "color 2 end", a blend to
  the third by "color 3 start" [documented: the four percentages' names in nif.xml;
  the schema calls them `color1_end_percent`, `color1_start_percent`,
  `color2_end_percent`, `color2_start_percent`, in file order]. The alpha follows none
  of those four: it is the second colour's all through, rising from 0 over
  `fade_in_percent` and falling to 0 from `fade_out_percent` to the end (the two fades'
  names [documented: nif.xml]; the rest [observed], "Which times the alpha follows"
  below). When
  "color 3 start" is not after "color 2 end" the second colour stays: the dirt dust has
  all four at 0 and only its second colour is not blank.
- **Rotation.** A starting angle and a turning speed, each ± its variation, the speed
  with a random sign when the flag says so; drawn as a turn of the square about the
  view direction.
- **Sub-textures.** Each rectangle is (u, width, v, height) [observed: sixteen of
  0.25 × 0.25 covering the texture]; a particle shows one, picked at random at birth.
- **Radius** is half the side of the square drawn.

- **Emitters driven by a model's sequence** [observed, `explosiongrenadefrag.nif`,
  2026-10-16]: an explosion model's systems sit under its own `NiControllerSequence`
  (`SpecialIdle_AreaEffect`, cycle type 2, stop time 5.03 s). Their `NiPSysEmitterCtlr`s
  carry blend interpolators; the sequence's controlled blocks give, per system name,
  interpolator ID `BirthRate` (a float interpolator: 400,000 for the flash, 800,000
  sparks, 2,400,000 smoke, 12,000,000 shrapnel) and `EmitterActive` (bool keys: on at 0,
  off at 0.00001 s). Reading [hypothesis]: a burst, rate × time on = 4, 8, 24 and 120
  particles, within each system's vertex count. Births are the rate times the time the
  emitter was on during the frame (`ParticleSystemDef::on_time`), so a burst is not
  lost or multiplied by the frame length.
- **Particle colours** are display values (the simple colour modifier's and the
  emitter's): converted to linear before they tint the unlit texture [hypothesis, as for
  unlit shapes' vertex colours, nif.md §6; the impact dust's 0.27–0.43 greys drew as
  0.57–0.69 when used as linear values, too pale and too visible on walls (owner,
  playtest list 5 item 48)].
  Converted once, as the mesh is built: the material leaves the shader's own conversion of
  unlit vertex colours off (`nvf_assets::particles` `take_linear_colors`). Since #2435 both
  ran, and the dirt dust's 0.27 drew as 0.06: a black cloud at noon [observed].
- **Blended squares in a stack** (#10052). That second conversion had hidden another fault:
  the colour factor of blended unlit shapes was fitted for a single sheet and darkens a
  stack of thin squares. Each square of a blended system now takes the colour and alpha with
  which the stack comes to what a blend in display values gives (nif.md §6 "Alpha blend of
  unlit shapes").
- **Alpha counted twice** (#10052) [hypothesis]. A blended system that tests alpha as well
  (`NiAlphaProperty` bit 9) has its whole alpha squared: the texture's, the colour
  modifier's with its fades, and the emitter's (`particles::count_alpha_twice`, squared in
  `nif_material.wesl` before the soft fade). One without the test has it once, and so has
  every additive or cut-out system: the light they add is as before. It explains the
  numbers below; nobody has seen why the original should do it.
  - With the test: a bullet's dirt dust, the swamp gas, an ashtray's smoke, a missile's
    fire. Their fades alone were squared before; the dirt dust, whose modifier alpha is 1,
    came out more than twice too dark and about twice too wide, the others a little too thick.
  - Without: a bullet's concrete dust, a chimney's and a missile launcher's smoke. Squared,
    the last two come out too faint or vanish; the concrete dust fits as it is.
  - No other field compared (emissive colour, material alpha, shader flags) separates the
    two groups.
  - Reach in `Fallout - Meshes.bsa`: 252 systems in 63 of the 307 models with particles
    [observed, counted with `fnvtool nif decode`], 129 of them in two models. By kind:
    explosions 13 models (all three systems of the missile's; of the frag grenade's only the
    shrapnel), dust and gas, small smokes, gore and spit, snow globes. By file name no
    muzzle flash, steam or placed fire.
  - **What would refute it:** a blended system with the test that is right with its alpha
    once and too thin with it squared, or one without the test that is only right squared.
    A frame of the original with one square alone over a plain wall would settle it.

  The share of the ground hidden at the thickest place (median) and how much brighter the
  smoke makes the picture there (display values, lowest and highest of the frames), the
  original [observed: p67a_thin_smoke_10052], NVForever with only the fades squared and
  with the whole alpha squared:

  | view | original | fades squared | whole alpha squared |
  |---|---|---|---|
  | swamp gas, 12:00 | 25 %, 13-23 | 31 %, 13-27 | 27 %, 11-29 |
  | swamp gas from above, 12:00 | 28 %, 11-27 | 32 %, 14-27 | 30 %, 15-31 |
  | swamp gas, 23:00 | 20 %, 7-12 | 32 %, 7-23 | 24 %, 4-20 |
  | ashtray, close | 6 %, 2-4 | 10 %, 4-6 | 7 %, 3-5 |
  | chimney from above, 12:00 (no test) | 46 %, 74-95 | 36 %, 55-66 | 40 %, 54-75 |

  The chimney's two columns are the same rule and show how much one run differs from
  another.

  The missile's smoke says the same, and more clearly, once its alpha no longer follows the
  colours' times (#10200, a test build; before that the smoke is gone too early to judge).
  Darkest part below the empty sky, three blasts each; the original's camera shakes, so it
  has no numbers here [observed by eye: p95b_explosion_size_in_the_air_10168]:

  | age | original | alpha once | alpha twice |
  |---|---|---|---|
  | 1.05 s | a thin grey haze | 74-76 %, a dense dark ball | 27-34 %, a thin haze |
  | 1.55 s | almost gone | 66-70 % | 16-20 % |

  The frag grenade's smoke has no test and is the same in both builds (60-65 % at 1 s;
  the original 65-70 % [observed: p108d_frag_smoke_fade_10052]).

  Open: the chimney's smoke hides too little, and the launcher's puff is fainter and
  shorter than the original's.
- **Which times the alpha follows** (#10200). The simple colour modifier names three
  colours, each with an alpha, four times for the colours and two for the fades
  [documented: nif.xml]. Until #10200 the alpha went from colour to colour at the colours'
  times, with the fades on top; the third colour's alpha is 0 in most systems, so a particle
  was gone as soon as that colour was reached. The original gives the alpha no part in the
  colours' times: it is the second colour's from birth, with only the fades on top. Two
  effects show it, neither with an alpha test ("Alpha counted twice" plays no part):
  - *Thrown dynamite's smoke* [observed: p108a/b/c_dynamite_trail_10052, three passes of a lit
    stick by night, the light its trail adds, the growth of the puffs taken out
    [hypothesis: linear]]. Its three alphas differ and its fade starts late, which tells the
    readings apart. Alpha beside that at 1 s of 3.3 s:

    | age | 0.35 s | 0.57 s | 1.55 s | 2.0 s | 2.25 s | 2.55 s | 2.82 s | 3.08 s |
    |---|---|---|---|---|---|---|---|---|
    | original | 0.81-0.91 | 0.95-0.98 | 1.02-1.03 | 0.98-1.03 | 0.81-0.87 | 0.56-0.58 | 0.28-0.34 | 0.11-0.12 |
    | second colour's, fades on top | 1 | 1 | 1 | 1 | 0.81 | 0.59 | 0.39 | 0.19 |

    By the colours' times it would start at twice the strength and be gone at 2.0 s; with the
    first colour's alpha to begin with and the second's from there, it would start at twice
    the strength too. Open: the first 0.4 s are weaker than this, and the end of the fade is
    a little thinner.
  - *A frag grenade's smoke* [observed: p108d_frag_smoke_fade_10052, three blasts]: darkest
    part 63-66 % below the sky at 0.2 s, 65-70 % at 1 s, 48-54 % at 2 s, gone between 3.0 and
    3.5 s. NVForever had lost it after about a quarter of a second.

  A flame thrower's fire comes up over its first third in the original, faint and blue at first
  [observed: p108e_flame_start_pilot, one burst]. That does not speak against the reading: the
  first colour of its puffs is a dark blue. NVForever's flame from the same view adds about
  half the original's light before the change and a little more after it; its shape differs
  for other reasons. Reach, counted over the base game's mesh archive:
  the mean alpha over a life changes by more than 0.05 in 576 systems of 143 models, and
  grows in all but two; explosions and debris first, also fires, splashes, thrown weapons'
  and energy weapons' impacts. Ordinary muzzle flashes and blood do not change. What would
  refute it: a system whose first or third colour's alpha shows in the original.
- **How many particles a shot gives** (#10052). An impact model whose puff comes from its
  add-on nodes emits for the length of its own animation, at the emitters' own rates
  [observed: p97b_impact_dirt_still_10052, p97c_impact_con_still_10052,
  p97d_impact_wood_still_10052; three shots each at a tenth of the speed, the camera still,
  flecks counted by eye, times to about 0.01 s]:

  | ground | animation | last new fleck | flecks |
  |---|---|---|---|
  | dirt | 0.100 s | 0.10, 0.10-0.11, 0.10 s | about 15 to 18, about 2 in each 0.009 s |
  | wood | 0.133 s | 0.10, 0.12, 0.11 s | 3, 4, 4, one each 0.035 s or so |
  | concrete | 0.267 s | 0.23, 0.23, 0.23 s | 7, 8, 8, one each 0.035 s or so |

  On wood and concrete the next fleck was due at the animation's end and never came. So it is
  neither a fixed time nor one burst, nor the impact record's effect duration, which
  p84a_sword_impact_dust_10052 had ruled out (next entry). NVForever takes the model away
  at that time too [design]. An impact model with particle systems of its own stays for
  the record's duration [documented: xEdit IPCT "Effect - Duration"].

  The same shots in NVForever (the same slabs, camera and shooter, one shot per ground):
  22 flecks in dirt, 4 in wood, 8 in concrete.
- **How a bullet's dust fades** (#10052) [observed: p100a_dust_fade_dirt_10052,
  p100b_dust_fade_con_10052, p100c_dust_fade_far_10052]. From 250 units, the view 14 degrees
  up, noon, clear. The dirt's dust gets wider and paler in patches, has faint traces at 1.3 s
  and is gone at 1.7 s, near the 1.5 s its file gives a square; the concrete's is still there
  at 2.1 s. Darkening of the sky at the thickest place and the width over 5 % of it in units,
  both games' pictures measured the same way with the flecks filtered out:

  | | 0.08 s | 0.19 s | 0.29 s | 0.5 s | 0.71 s | 0.81 s | 1.02 s |
  |---|---|---|---|---|---|---|---|
  | dirt, original, slowed to 0.1 (1 shot) | 14 %, 23 | 20 %, 29 | 22 %, 35 | 16 %, 46 | 15 %, 59 | 13 %, 68 | 10 %, 59 |
  | dirt, NVForever (2 shots) | 22-25 %, 26-29 | 23-27 %, 29-33 | 24-26 %, 31-34 | 19-24 %, 37-39 | 10-14 %, 27-35 | 9 %, 20-34 | 5 % |
  | concrete, original, slowed (2 shots) | 26-29 %, 22-23 | 33-36 %, 25-26 | 35-38 %, 23-25 | 31-35 %, 30-31 | 25-33 %, 37-40 | 22-32 %, 40-44 | 22-31 %, 46-53 |
  | concrete, NVForever (2 shots) | 22-27 %, 20-22 | 29-30 %, 23 | 33-38 %, 24-25 | 33-40 %, 32-33 | 31-38 %, 38-39 | 30-37 %, 40-42 | 29-35 %, 46-47 |

  Single pictures of the original's dirt at normal speed: 15 to 23 % between 0.06 and 0.5 s,
  16 % at 0.64 s, 11 % at 0.78 s. The dirt's last third is still a little paler and
  narrower here. The clouds move, so readings under about 9 % after 1 s are not the dust's.
- **A puff's depth** [design]: the depth its squares are blended for (nif.md §6
  `stacked_blend`) counts only what the emitter gives in the time the model stays, the
  mean over the time the puff is in the air (`ParticleSystemDef::puff_deep`). Puffs of one
  length share a system and a material of their own (`AddonEmitter::puff`). Shots that raise
  dust on one spot faster than it settles lie deeper than that. Only impacts say how long
  they stay; muzzle flashes and explosions are blended as emitters that go on.
  A model without an animation of its own (the Ripper's on flesh, 0.06 s) counts as well,
  by the record's duration; until #10479 it was blended as an emitter that goes on.
- **The splat of the blood impacts** (open; #10479). `mpsbloodsplat01.nif`, the blood of the
  Ripper's impact, has three systems: `pBloodSpraySmall` (small drops), `pBloodMist` (the red
  cloud) and `pBloodSplat01`, squares that grow to a radius of 22 in 0.17 s, blended ONE / ZERO
  with an alpha test above 2 [observed: `fnvtool nif decode`]. Read literally the last is drawn
  solid. Tried in NVForever, that gives flat, hard-edged shards as large as a head. The
  original held against a person shows small round drops and the red cloud only, in 100
  pictures at a tenth of the speed and in 60 from behind the player [observed: p164c]. So
  something keeps the splat from being seen there, and what is not known. NVForever blends it
  as an ordinary particle, which leaves it hardly visible.

- **A held blade's effect** (#10479). The Ripper held against a person hits on every frame,
  but its blood and dust come in short bursts: new drops about once a second, and the dust
  darkens the sky by 20 % at most, 0.1 s after the first hit, and falls to nothing by 1.3 s
  while the hits go on until 0.9 s; in a contact of 3.5 s the sky is clear of it from about
  2.9 s [observed: p164c]. An effect left on for the whole contact does not fit: tried here,
  its dust darkened the sky by up to 60 % and hid the blood. So a held blade shows its impact
  once a blow, one a second, as before.
- **An impact's duration does not decide how much dust it raises** [observed:
  p84a_sword_impact_dust_10052]. The sword's and the 10mm pistol's dirt impacts name one model,
  and the sword's lasts about a quarter as long. The pistol fired with either, three shots each
  in slow motion, raised as many flecks (7 to 18 and 8 to 11 darkened squares at 0.11 s) and the
  last were gone at 0.23 to 0.29 s. Four times the pistol's duration brought no later flecks.
  Four swings of a melee weapon at the ground raised nothing; walls and objects were not tried.

## 3. Engine

- `ModelNode::addon` carries a `BSValueNode`'s value; the shot effects
  (`nvforever::shot_fx`) give each such node an `AddonEmitter` when they spawn a flash,
  projectile or impact model.
- `ModelCtx::particles(path)` reads a file's `NiParticleSystem`s into
  `ParticleSystemDef`s (emitter, rate and keys, modifiers above, material from the
  system's own properties). Block types it meets and does not read are listed
  (`unread`) and logged with the system.
- `nvforever::particles`: one live system per ADDN system; `emit` (births at each
  emitter, the fraction of a particle owed kept by the system, so emitters that live a
  single frame are not rounded away [design]), `simulate`, `draw` (one mesh per system
  rebuilt each frame, a camera-facing square per particle, with texture rectangle and
  vertex colour).
- `ModelEmitter`: a model's own systems emitted from where its emitter objects are in
  the file, under the model's entity; the shot effects put one on each explosion model
  (`shot_fx`, the EXPL's `MODL`) and each impact model (an explosion's dirt impact,
  `ImpactExplosionDirt.nif`, throws debris particles of its own).
- Log: `particles: add-on node <n> <model>: <systems>` (or `particles: model <path>:`)
  on first use, each system with its rate, size and what it has beyond the common
  modifiers (mesh emitter, strips, bombs, colliders, colour keys, keyed fields); at exit
  `particles: <born> born in <n> add-on systems, at most <n> alive at once`, then
  `particles: born in <file>: <system> <count>, …` for each file whose systems emitted.

## 4. Checked [observed 2026-10-11, `--play` at Goodsprings, exit 0, "run finished"; screenshots kept privately]

- Minigun, third person, aimed at the ground 300 units ahead: sparks round the flash,
  a grey cloud of muzzle smoke and impact dust ahead of the barrel; "475 born in 6
  add-on systems, at most 352 alive at once". Systems named in the log: gun sparks
  (22), metal-burn smoke (5), and by surface concrete dust and debris (6, 8), dirt
  dust and debris (4, 13), wood debris (9).
- Missile launcher: a trail of white smoke puffs along the missile's path (add-on 24,
  29 particles in its 0.33 s of flight).
- Flamer: flame particles are born (add-on 36, two systems) and burn about 600 units
  out; near the nozzle the flame is thin (§5).

## 5. Not built, open

- Built 2026-10-19: `NiPSysModifierActiveCtlr` for gravity and drag modifiers
  (explosion-effects.md §3).
- Built 2026-10-20 (§6): mesh emitters, strip systems, the bomb modifier, planar
  colliders, the colour-key modifier, the emitter and gravity float controllers and
  keyed birth rates.
- Built 2026-10-20: models placed in cells emit their own particle systems and their
  add-on nodes' (`world::spawn_emitters`), from a holder at the reference, while the
  reference is shown. Gomorrah's roof fires are two such STATs in TheStripWorldNew:
  ref `0013BA36` (`NVFiregomorrah01`, `effects/nv/nvfiregomorrah01.nif`) and ref
  `00174ECC` (`NVFiregomorrah02`, scale 1.2); each file is one looping box-emitter
  system with `explosionfire01.dds` plus a `BSValueNode` add-on node 14 (ADDN
  `MPSFireSmall01`) [observed, `fnvtool world refs`, `fnvtool nif decode`, 2026-10-20].
  A reference's scale moves and sizes the emitter box but not the particles' radii
  [hypothesis: the game's rule not known] (one model excepted since #5841, §7.7). An add-on node below a `BSDamageStage` node
  emits only while its reference is at one of that node's model damage stages (a
  motorcycle's smoke once it is damaged, never on the Prospector Saloon's static bikes):
  `destruction-stages.md`.
- Not built: turbulence, spawn on death, the ADDN's sound and particle cap (spherical colliders: §7.3).
  The dust devils' path: §6.8 (built 2026-10-23). Placed smoke drawn since the 2026-10-20 change (drew nothing before):
  `effects/fxlightsmoke.nif` (10 placed in FalloutNV.esm), `dlc03/effects/
  dlc03fxdarksmoke.nif` (13, Primm), `effects/nv/fxtiresmoke.nif` (16),
  `clutter/ashtray/ashtray03smoke.nif` (19), `effects/fxhelios_steam.nif` (8)
  [observed, `fnvtool world refs`, `fnvtool nif decode`, 2026-10-13]. The more common
  smoke wisps and ground smoke are meshes with scrolling textures (nif.md §6
  "Controllers outside sequences").
- The flamer's flame, a sparse run of puffs until 2026-12-27: §5.1.
- Open: everything tagged hypothesis in §2 is a reading of field names checked only
  against how the effects look; none of it is compared with the game frame by frame.

### 5.1 The flamer's flame (#10206, 2026-12-27)

Measured in the original, from the side at 1,000 units; distances are along the flight from
the muzzle [observed: `p120a_flame_single_shot_10206`, single shots at `sgtm 0.1`, times in
game seconds; `p120b_flame_burst_10206`, bursts of ten at normal speed]:

- New puffs appear within about 30 units of the muzzle until 0.31 s after a shot, none
  farther out. The projectile's flight is over far sooner.
- The foremost puff is at about 200 units after 0.07 s and 600 after 0.19 s. One shot's
  light is brightest at 0.46 to 0.49 s and gone by about 0.85 s.
- In a burst, light reaches 655 to 876 units (the picture ends there); 82 % of it lies
  between 200 and 600 units, about 8 % beyond 600.
- Strips: long level ribbons near the muzzle at normal speed (100 to 150 units, by eye),
  8 to 20 units long at a tenth of the speed. So the trail is probably recorded in real
  time [hypothesis]; ours is recorded in game time and is compared at normal speed only.

**Where** [observed]: the flame's model stands where the shot left, so its systems (add-on 36
and its own strips) give birth there. Until this date the model flew with the shot and strung
the births out along its way.

**How long.** The controllers of all three emitters (`FirePuffs03`, `FirePuffs04`,
`FireStrips01`) run from 0 to 1/3 s, with on/off keys on at 0 and off at 1/3 s; flags 72,
whose cycle bits read as loop [observed: `fnvtool nif decode`]. A shot's flame plays one pass
of them [hypothesis: supported by the 0.31 s measured, at the recording's spacing of pictures;
the files' loop alone would go on]. It stands for the longest pass among its emitters, taken
from the files, and each emitter stops after its own. The PROJ's Fade Duration is not it: far
shorter than the time measured [observed: `fnvtool esm decode`, `FlameProjectile`,
`FlameProjectileANT`]. A flame whose emitters nothing ends flies as before [design].

**Shots closer together than a pass.** Both puff systems serve two emitters at most
(`max_emitters`); the strips' ordinary `NiPSysEmitterCtlr` has no such limit [observed: the
same]. A burst adds only about 1.4 times the light of one shot at its brightest [observed].
Whether two at a time gives that in ours is open: our pictures are not measured yet.

It stays put in the world while the shooter moves [hypothesis]; only a still shooter was
measured. Hits, damage and sounds are combat's and unchanged. Code: `nvforever::shot_fx`
(`flame_pass`), `nvforever::particles` (`emit_once`); smoke `flamer-flame-from-the-side`.

## 6. The rest of the weapon effect models [2026-10-20]

A census of the 257 models the PROJ (`MODL`, `NAM1`), EXPL, IPCT and ADDN records of
FalloutNV.esm and the add-on plugins name [observed: the records' model strings,
decoded with `fnvtool nif decode --schema schemas/nif`; two PROJ models name files that
are in no archive, `sonicredprojectile01.nif` and `sonicredmuzzleflash01.nif`] found
these particle blocks unread before this date. Field names and enum values are
documented (nif.xml, `schemas/nif/particles.json`); what they do is a reading of the
names [hypothesis] unless tagged otherwise.

### 6.1 Mesh emitters (`NiPSysMeshEmitter`, 21 models)

- Fields [documented]: the common emitter fields (speed, declination, planar angle,
  colour, radius, life, each with its variation), `emitter_meshes` (geometry blocks of
  the same file), `initial_velocity_type` (0 use normals, 1 random, 2 use direction),
  `emission_type` (0 vertices, 1 face centre, 2 edge centre, 3 face surface, 4 edge
  surface) and `emission_axis`.
- In the census [observed]: every one has velocity type 0 and emission axis (1, 0, 0);
  44 have emission type 3, 1 has type 4 and 5 list no mesh at all. The meshes are
  `NiTriStrips` with normals, most of them hidden (flags bit 0), placed under nodes
  named for what they emit from (`EmitterCenterAll`, `pCloudGroundEmit02`,
  `EmitterShockWave`); 10 to 107 vertices.
- Reading: a particle starts on a mesh picked at random (each mesh as likely), at a
  point the emission type gives: a vertex; a face's or an edge's centre; a point
  anywhere on the faces, a face picked by its area; a point anywhere on the edges, an
  edge picked by its length. Velocity type 0 throws it along the mesh's normal there
  (on a face, the vertex normals blended at the point), turned off it by the
  declination and planar angle as a box emitter's +z is; 1 any way at random; 2 along
  `emission_axis` in the mesh's frame. All in the mesh's place in the file times the
  model's place in the world.
- Drawn or not [observed: `fnvtool nif decode` of every mesh-emitter model in the base
  and DLC archives; the original not checked]: most emitter meshes carry the hidden flag.
  Of those that do not, some name a texture and are made to be seen (the projector's
  beam `ProjectorLightFX01`, the waterfalls' sheets in `nv_waterfall.nif` and
  `nvdlc03waterfall.nif`, Mothership Zeta's `BurningEdges`); the rest name none: a
  bare material, or a shader with an empty texture name (`fxfallingrocks01/02.nif`'s
  `eFallingDebris`, the Lonesome Road nuke's emitters, Point Lookout's crash dust,
  Mothership Zeta's ring fireballs, the Helios laser's shock wave). [hypothesis, #8787]
  An emitter mesh that names no texture is a placeholder and is not drawn; one with a
  texture is drawn. Particles start on both. Drawn, the falling rocks' mesh showed as
  plain white triangles by a Zion cliff (player report).
- No meshes [design]: `explosionfiresmall01.nif` (the ADDN FireSmall01) and two DLC
  proton explosions list none. These emit from the system's parent node, which in
  these files and the box emitters' is named `<system>-Emitter` (`Flame-Emitter`)
  [observed], about its +z. In the game such an add-on may emit from the mesh it is
  attached to (a burning body); not known.

### 6.2 Strip systems (`BSStripParticleSystem`, 2 models)

- `projectiles\flamerflame01.nif` (every flamer projectile, FlameProjectileANT,
  Dragon's Breath) and `nvdlc05\effects\nvdlc05cleansinglame01.nif` (Cleansing Flame):
  one system `FireStrips01` each, a `NiParticleSystem` by its fields with a
  `BSStripPSysData` (`bs_max_vertices` 12, `max_point_count` 4, start and end cap size
  0, eight sub-texture rectangles of 0.25 × 0.5) and a `BSPSysStripUpdateModifier`
  (`update_delta_time` 1/30 s) [observed]. Box emitter 3,300 ± 495 units/s along the
  barrel, radius 128 ± 32, life 0.37 s, 30 a second.
- Reading: each particle drags a strip of at most `max_point_count` points behind it:
  where it was, recorded every `update_delta_time`, and where it is. The strip is drawn
  as a ribbon through its points, facing the camera, as wide as the particle's square
  would be (radius × grow/fade scale, twice over), the texture rectangle's width across
  it and its height along it, the oldest point at the rectangle's bottom; colour and
  alpha as the particle's. A particle with fewer than two points is not drawn. At
  3,300 units/s three segments of 1/30 s make a flame about 330 units long, which fits
  a flamer's 640-unit reach.
- The flame model is a projectile model: its own systems are emitted while the
  model is drawn (`ModelEmitter` on projectiles, §3; for how long and where: §5.1), as its
  add-on node 36 is.

**The flamer in the original** (#10206), from the side at 1,000 units, at 01:00; distances
along the flight from the muzzle, the picture ending at about 877 units [observed:
p120a_flame_single_shot_10206, three shots at `sgtm 0.1`, times in game seconds;
p120b_flame_burst_10206, six bursts of ten at normal speed]:
- **Births**: new small puffs appear within about 30 units of the muzzle until 0.31 s after
  a single shot, in all three.
- **Speed**: the foremost puff slows from about 3,500 to 4,300 units/s to about 2,800 to
  3,000 in the first 0.23 s; the first strip from about 2,700 to about 2,000. Most of the
  light is slower and lies between 200 and 600 units at 0.4 s.
- **End**: the light is brightest at 0.46 to 0.49 s; little is left at 0.75 s.
- **A burst** reaches 655 to 876 units (middle value 776). 82 % of the light it adds lies
  between 200 and 600 units, about 8 % beyond 600. It is gone about 0.8 s after the last shot.
- **Strips** last about 0.2 to 0.25 s each. At normal speed the clear ones near the muzzle
  are nearly level, about 100 to 150 units long and 10 to 30 high (by eye). At a tenth of the
  speed they are upright streaks, 8 to 20 units long and 40 to 120 high. So the trail is
  recorded in real time, not in game time [hypothesis, from the two lengths].

### 6.3 Bomb modifier (`NiPSysBombModifier`, 8 models)

- Fields [documented]: `bomb_object` (a node), `bomb_axis`, `decay`, `delta_v`,
  `decay_type` (0 none, 1 linear, 2 exponential), `symmetry_type` (0 spherical, 1
  cylindrical, 2 planar).
- In the census [observed]: decay type 1 in all; spherical in the explosions and the
  dirt impact (delta-v 4,050 to 11,790, decay 198 to 1,000), cylindrical with axis z in
  the laser, pulse and laser-sting projectiles (13,500; 9,000; 81,000). The dirt
  impact's bomb object is its debris emitter's own node and a modifier-active
  controller has it on for the first 0.2 s.
- Reading: a push of `delta_v` units/s² away from the bomb object (spherical: from its
  point; cylindrical: from the line through it along its axis; planar: from the plane
  through it across its axis), scaled by the distance d: 1 with no decay,
  max(0, 1 − d / decay) linear, e^(−d / decay) exponential. Switched on and off as the
  other modifiers are (§2, explosion-effects.md §3).

### 6.4 Planar colliders (`NiPSysColliderManager` + `NiPSysPlanarCollider`, 4 models)

- Fields [documented]: the manager names its first collider; a collider has `bounce`,
  `spawn_on_collide`, `die_on_collide`, `collider_object`, `next_collider`, and a
  planar one `width`, `height`, `x_axis`, `y_axis`.
- In the census [observed]: one collider each, axes x and y of a node named
  `Deflector01` below the emitter (the dirt impacts: 1,200 × 1,200, bounce 1, die on
  collide; the flash-bang: 1,024 square, bounce 1; the shovel dirt: 385 × 362, bounce
  0.1).
- Reading: the plane through the collider object spanned by its x and y axes, a
  rectangle `width` by `height` about the object. A particle that crosses it within
  the rectangle dies when `die_on_collide`, else it is put back on the plane and the
  part of its velocity across the plane turned round and multiplied by `bounce`.
  Spawning on collision is not built (spawn on death is not either).

### 6.5 Colour keys (`NiPSysColorModifier`, 1 model)

- `fxhelios_charging.nif`: an `NiColorData` with keys at 0, 0.5 and 1 [observed].
  Reading: the keys are over the share of its life a particle has lived; the colour
  replaces the emitter's colour as the simple colour modifier's does.

### 6.6 Float controllers and keyed birth rates

- `NiPSysEmitterSpeedCtlr` (11 models), `NiPSysGravityStrengthCtlr` (8),
  `NiPSysEmitterInitialRadiusCtlr` (4), `NiPSysEmitterDeclinationVarCtlr` and
  `NiPSysEmitterPlanarAngleVarCtlr` (1 each) [documented: nif.xml names;
  observed counts]: each names its modifier (`modifier_name`) and carries a float
  interpolator, keyed (`NiFloatData`) in the gore sprays and the zap impacts, a blend
  interpolator in the explosions, whose sequence gives the keys in a controlled block
  with that controller type and the modifier's name as controller ID [observed:
  `explosiongenericl01.nif` gravity 270 to 45 over 0.17–0.67 s; `bloodspraylimb01.nif`
  speed 190 to 6 over 4 s].
- Emitter birth rates keyed over time [observed: 17 controllers, e.g. the big fiery
  explosion's ground cloud 60, 150, 360 a second over its first 0.3 s, the limb blood
  spray 150 to 210 then 0 by 3 s]: before this date a keyed rate was read as the
  interpolator's lone value (none, so 0 or the sequence's) and those systems emitted
  nothing.
- Reading: the value replaces the field it names, sampled at the emitter's time
  (an emitter's when a particle is born; for gravity strength the time of the emitter
  the particle came from, as modifier-active keys are), brought into the controller's
  start and stop by its cycle type (`nvf_assets::anim_play::OwnCycle`); a sequence's
  keys on the sequence's time and cycle. Births in a frame are the rate at the middle
  of the frame times the time the emitter was on.
- After this [observed 2026-10-20]: every particle block type in the 257 models is
  read (the census's types: the emitters, modifiers, colliders and controllers above
  and those of §1–§3); smoke scenarios `fatman-explosion-particles`,
  `flamer-strip-particles` and `missile-impact-particles` check the log lines and that
  no `not read` is logged for them.
- Code: `nvf_assets::particles` (`EmitterMesh`, `Strip`, `Bomb`, `Collider`,
  `FloatKeys`); `nvforever::particles` (emission from meshes, bomb push, collisions,
  trails, ribbons).
- Not built: spawning on collision; the strip's cap sizes (0 in both files). Emitters a
  model's sequence moves or keys: §6.7–§6.9.

### 6.7 Drawn models whose sequences drive their emitters [2026-10-24]

- **The models** [observed: `fnvtool sim activator-models`, FalloutNV.esm]: 21 activator
  bases have sequences with `NiPSysEmitterCtlr` tracks: REPCONN's rocket bay `repbay.nif`
  (RepconDome; Forward, Right, Left), the force-field glows (`forcefieldrightglow02.nif`,
  35 references, and the left one; Forward loops 25 s, Backward 7.2 s clamped), the
  protectron pods (Open, Close), the vertibird encounters, the B-29s
  (`b29_riseanim.nif`, `b29_bombanim01/02.nif`), the Hoover Dam AA gun and the Fort's
  howitzer. Scripts start every one: the force fields' `OnLoadPlayForwardSCRIPT` plays
  Forward on load and another script Backward to power them down; RepconLaunchSCRIPT
  plays the bay's Forward, then Right (or Left, sabotaged) [observed: `fnvtool sim
  playgroup-calls`].
- **`repbay.nif`** [observed: `fnvtool nif decode`]: 56 systems, each under a node named
  `<system>-Emitter` that hangs from a node the sequences move (`objBase`, `Rocket01`…
  `Rocket21`; the sequences' 26 transform tracks move the doors, the platform, the
  rockets and debris). The systems' own `NiPSysEmitterCtlr`s carry blend interpolators;
  each of the three sequences gives every system a `BirthRate` (a lone float) and an
  `EmitterActive` track. Most `EmitterActive` tracks are a `NiBoolInterpolator` with a
  lone value and no keys: `PFire01` is false all through Forward and Left, and in Right
  has keys off, on at 0.5 s, off at 1 s; `PCloud04` is off in Right and Left, and in
  Forward off then on from 18.3 s to the end; `PCloudRise` on from 10 s to 18.3 s of
  Forward. Bomb and drag modifiers are switched per sequence too
  (`NiPSysModifierActiveCtlr`, `NiBoolTimelineInterpolator`).
- **Before this**: a track without keys was read as no track (always on), and only the
  first sequence's tracks were read, on the emitter's own time from load. The bay's fire
  and smoke burned from the moment it was drawn, at the rockets' resting places inside
  the closed dome; at the launch nothing showed [observed 2026-10-24: the REPCONN launch
  spot check, 2.2 million particles born, none on screen].
- **Reading** [hypothesis, from the data above and as the sequences' other tracks act]:
  - A `NiBoolInterpolator` without keys is its lone value from 0 (an undefined value, as
    a blend interpolator's, is no track).
  - A placed model drawn with its own nodes (`object_anims::GroupRig`) whose sequences
    drive a system emits by the sequence playing on it (`Playing`, the name a script
    plays), on that sequence's time from its start: its on/off and birth-rate tracks,
    and the emitter fields it keys (`NiPSysEmitterSpeedCtlr`…). A sequence that does not
    name the system, or none playing, leaves it off: an emitter whose controller
    leaves everything to sequences has nothing to emit by. A clamped sequence holds its
    end, the last key's state going on (Forward leaves the bay's clouds on until Right
    replaces it).
  - It emits from its emitter object's node as drawn, so the sequence's moves carry it
    (the exhaust rides with the rockets).
  - A modifier switched by the sequences follows the keys of the sequence the particle
    was born under, on that sequence's time.
  - Models not drawn with their own nodes (explosions and shot effects, `shot_fx`) keep
    the first sequence's tracks on the emitter's own time, as before.
- Code: `nvf_assets::particles` (`SequenceEmission`, `ParticleSystemDef::sequences`,
  `ModifierActive::by_sequence`, `Emitter::object`); `nvforever::particles` (`emit`,
  `simulate`). Log: the model's line ends `; <n> driven by the sequences [<names>]`, and
  `particles: <ref> <path> emits as its <sequence> says: <k> of <n> systems` when a
  sequence begins. Smoke `repconn-rocket-launch`.
- **Sequences that drive only particles** [2026-12-14, #7223]: Point Lookout's
  `dlc04fxceilingcrashdebris.nif` and `dlc04fxdoordustblast01.nif` have one sequence,
  `Forward` (4.92 s and 9.90 s, clamped), whose tracks are all particle controllers
  (`NiPSysEmitterCtlr` and the emitter speed, radius, life span and gravity ones) and move
  no node [observed: #7223, from the Fallout 3 GOTY `PointLookout.esm` meshes]; a script
  plays it (`DLC04MansionWingBlockFX01SCRIPT`, `PlayGroup Forward 0`). Such a model had no
  rig (the groups were the sequences that move, show, light or morph something), so
  `PlayGroup` found nothing to play and its emitters ran the sequence once on their own
  age, from the cell's load [observed: the player's log in #7223]. Now [design]: a named
  sequence with a `NiPSys…` track on one of the file's particle systems, and nothing else
  that counts, is a group of the rig when at least one such sequence is not Idle,
  SpecialIdle, Open or Close (`nvf_assets::model::particle_only_groups`); its Idle (else
  SpecialIdle) of that kind is then the rig's idle and plays from load. A model whose only
  particle-only sequence is its Idle stays unrigged, emitting from load as before. Log:
  `<path>: sequence(s) [<names>] drive only its particle systems: rigged so scripts play
  them`.
- A mesh emitter's meshes, and the bombs under a moved node, move by the node's keys on the same sequence time (§6.8, `Mover`, 2026-10-25). Not built: gravity strength keys
  come from the first sequence only.

### 6.8 Emitters a sequence moves: the dust devils [2026-10-23]

Owner report 2026-10-23 (Goodsprings, screenshots and a game video): the dust devils
whirled in one spot for good and drew white; in the game a brown column travels along the
ground and fades. `effectsmbientxdustwhirlwind01.nif` (`FXDustWhirlWind01`, 47 placed in
WastelandNV, 7 around Goodsprings) [observed, `fnvtool world refs`, `fnvtool nif decode`]:
- One sequence, `Idle` (cycle type 0, loop; 0 to 12 s), whose
  `NiMultiTargetTransformController` drives node `FXDustWhirlWindMover` with a
  `NiPathInterpolator`: flags 18 (bits `curve_type_open`, `constant_velocity`
  [documented: nif.xml PathFlags]), follow axis 0, path keys (quadratic) at 0, 0.5 and 1
  from (−767, 51, −227) through (117, 73, −227) to (797, −173, −209): about 1,600 units;
  percent keys (linear) 0 at 0 s to 1 at 12 s. The mover's rest place is the path's start.
- Under the mover: the hidden mesh `EmitterpStorm:0` (32 vertices, radius 31), the bomb
  object `PBomb01` (194 above), and the emitter nodes of two systems that both emit from
  that mesh (`NiPSysMeshEmitter`, face surfaces, along the normals) and are pulled in by
  the bomb: `pTornadoWisps` (`FXWisps02.dds`, 7.5 a second, at most 19, radius 165, life
  4 s, colour 0.478 0.463 0.435 alpha 0.6) and `pTornadoDebris` (`FXDebrisGen01.dds`, 60
  a second, at most 200). The sequence keys both emitters on from 0 to 12 s and their bomb
  modifiers on over the same time.
- Textures [observed, decoded]: `FXWisps02.dds` light grey (mean 199, 196, 192 where
  alpha is above 20; mean alpha 19 of 255), `FXDebrisGen01.dds` (187, 181, 174; mean
  alpha 50). The dust's brown is the systems' grey-brown colour over these, laid thinly
  over the desert floor.

How the engine plays it [hypothesis]:
- `NiPathInterpolator` (`fnv_nif::anim::PathChannel`): the place is the path's keys at the
  key time the percent keys give; with `constant_velocity` the share is of the curve's
  length (measured on 512 samples), else of its key times. Rotation and scale are the
  node's own. `follow` and `bank` are not read: the three ambient files with a path
  (`fxdustwhirlwind01.nif` flags 18, `fxambdust01.nif` 16, `megatonfanltrays01.nif` 16 on
  all six of its paths) set neither and have follow axis 0. The drawn model plays it like
  any transform track.
- A particle system whose emitter object (or first emitter mesh) is at or below a node
  that a sequence of the file moves (`nvf_assets::particles::Mover`, the first sequence
  with a keyed transform track for the nearest such node) emits from that node's place at
  the emitter's time on the sequence's cycle: every place of the file (emitter, meshes,
  bomb) is moved by the node's keyed place over its rest place. The holder's clock starts
  when the reference's emitter appears, as for the emitter controllers' keys (§6.6); it is
  not tied to the drawn model's sequence clock (the dust devil's drawn parts are hidden).
- Particles live in the world (`world_space`), so a moving emitter leaves a trail that
  fades over the particles' life; each 12 s the mover starts again at the path's start.
- Log: the system description ends `moved by <node> (<cycle> s)`. Smoke
  `dust-whirlwind-path` (frames `dust_whirlwind_*.png`).
- Open: the dust's look against the game frame by frame; the colour comes from the
  display-value blend of unlit shapes (nif.md §6 "Alpha blend of unlit shapes", same
  branch history); whether the game restarts the walk at once or waits.

### 6.9 Which sequence keys a placed model's systems; keyed particle alpha [2026-10-23]

An audit of every placed model with a sequence, controllers or particle systems
[observed: `fnvtool world refs` over all 14 worldspaces and the interiors of
FalloutNV.esm, `fnvtool nif stats` and `nif decode` of `Fallout - Meshes.bsa` and
`Update.bsa`: 754 models, 22,024 references; 81 models, 1,239 references with systems
of their own] found three gaps for emitters:
- **The first sequence of the file won.** The rate, on/off and modifier keys a
  sequence gives a system were taken from the first sequence in the file that drives
  it. `nvbouldersm.nif` (89 MSTT) has `Forward` (dust on for 13.3 s) before
  `SpecialIdle` (off): each boulder puffed dust when drawn. Also `protectronpod01.nif`
  (15, steam), `nvnellisartillery.nif` (3, a firing burst every 3.33 s),
  `forcefieldrightglow02.nif` (36, `Forward` with rate 0 hid `Backward`'s shock).
  Now `Idle`, then `SpecialIdle`, then the rest in file order (`particles.rs`
  `sequence_order`) [hypothesis: a placed model plays its Idle, else SpecialIdle; other
  groups wait for a script or the game]. Groups a script plays (`PlayGroup`) do not
  yet key a placed model's emitter.
- **Keyed particle alpha.** A system's own `NiMaterialProperty` can carry an
  `NiAlphaController`, its own or keyed by a sequence: `sanddust02.nif`'s `PCloud01`
  (8 placed, 2 by Goodsprings) stores alpha 0 and keys 0 → 0.05 (0.67 s) → 0.05 (4 s)
  → 0 (6.3 s) over its 45 s Idle; its colour runs (0.90, 0.77, 0.56) → (0.69, 0.58,
  0.40). The material was built with the stored alpha, so the brown puffs were never
  seen. Now the keys are read (`material_alpha_keys`), the material gets alpha 1 and
  each particle's alpha is scaled by the keys at the emitter time it is drawn at
  (`nvforever::particles::keyed_alpha`) [hypothesis: the material alpha multiplies the
  particle's colour alpha as for shapes]. Also `projectorlightfx01.nif` (2): its motes
  flicker with the beam.
- **Random Anim Start.** `FXDustWhirlWind01` and `FXDust02` bases have the flag (MSTT
  record flag 0x10000): the drawn rig starts its Idle at a phase spread by reference
  (animation.md §8) while the emitter started at 0, so the dust and the rig's sound node
  were out of step and devils streamed in together moved in lockstep. The emitter's time
  now starts at the rig's phase (`ModelEmitter::placed_from`).

`sanddust02.nif` as a whole [observed]: Idle 45 s, loop. Over 0–5.3 s `DustVortexSlide`
(the two sheets) and `PCloud01-Emitter` move 510 units along x and 102 up (157 linear
keys), the sheets' alpha goes 0 → 0.5/0.35 → 0 and their textures scroll; the box
emitter is on 0–3.67 s; then nothing shows for about 39 s. Smoke `dust-vortex-cycle`. Drawn models whose sequence drives their systems (§6.7) take the rate, on/off keys and the mover's time from the sequence playing on the drawn rig; the order here is for the rest.

Left for later (the same audit): visibility tracks of a plain rig's Idle are not applied
(`fxelectricarc01/02.nif`, 29; `gomorrahlightslowerlevel.nif`) nor
`fxdustmeshtube01.nif`'s own `NiVisController`; `NiLightColorController` is not read (91
LIGH references: `lamplightwarm.nif`, `klaxonglow.nif`, `nukacolavendlightblink.nif`).

## 7. Placed particle systems: the survey and what was still missing [2026-10-21]

The survey [observed: `fnvtool world refs` over every worldspace and interior cell of
FalloutNV.esm, joined with `fnvtool nif stats` of `Fallout - Meshes.bsa` and `Update.bsa`,
the base archives only; `fnvtool nif decode` for the fields below]: **1,920 placed
references of 106 model files** hold a particle system or an add-on node. 81 files (1,239
references) have systems of their own (`NiParticleSystem`, `BSStripParticleSystem`), 25
files (681 references) only add-on nodes; 97 of the references start disabled. The most
placed: `barrel02firelight.nif` (278 LIGH, add-on node 14), the ambient dust motes
`fxlightdustparticleswide02.nif` / `wide01.nif` (161 and 129 STAT), `nvbouldersm.nif` (89
MSTT), `fxradiationdust1x1.nif` (80), `fxfiresmall01.nif` (77, add-on 14), the Gomorrah
sconce `neoclassicalsconcefire01.nif` (76), `fxambdust02.nif` (69), `fxsmokemed01.nif`
(68, add-on 2), `fxfiremed01.nif` (63, add-on 0). The "about 66 smokes" of playtest list
4 item 16 (§5: light smoke, Primm's dark smoke, tyre smoke, ashtray smoke, HELIOS steam)
are among them.

Since 2026-10-20 render streaming gives every one of these an emitter (§5). Why many
still drew little or nothing, by group:

### 7.1 One pool for every reference of a file (1,239 references; fixed)

A model's own systems were one live system per file: every placed copy emitted into the
same particles, capped at the file's vertex count. The sconce's flame system holds 14
(`bs_max_vertices`), so Gomorrah's floor of 43 sconces shared 14 flames; the loaded copies
of the wide dust motes shared 60 particles [observed: the data blocks' vertex counts]. These systems are plain `NiParticleSystem`s with an
`NiPSysEmitterCtlr` (no `max_emitters`, no `BSMasterParticleSystem` above them), so they
are read as one system per copy of the model, as any other block of a placed model is
[hypothesis; the master systems of §2 are the ones made to be shared].
Now each placed reference (render streaming's and a script-enabled one's) has its own
live systems, made when it first emits and dropped once its emitter is gone and its last
particle has died. Shot-effect models (flashes, impacts, explosions) keep one pool per
file, as before (their emitters live a frame or two and the system keeps the owed part
of a particle, §3).

### 7.2 A master system serves `max_emitters` emitters (681 add-on references; changed)

An ADDN's master system serves at most its controller's `max_emitters` a frame [§2]:
`mpsfiresmall01.nif` (add-on 14, the barrel fires and `fxfiresmall01`) 10, with 70 and 130
particles; `mpsfiremed01.nif` (add-on 0) 15; `mpssmokemed01.nif` (add-on 2) 9;
`mpssmokesmall01.nif` (add-on 35) 5 [observed]. The emitters were served in no set order,
so with more barrel fires loaded than that (38 in `OVNorthSewers01`) the ones burning
were any ten. Now the emitters nearest the camera are served first [hypothesis: which
emitters the game serves when there are more is not known; nearest-first keeps the fires
in view burning]. The particles of the system stay shared (its vertex count).

- The systems of a master are drawn in the place their emitters stand in now. A seamless
  door swaps the two places' roots, and the shared system stayed with the one it was made
  in, on layers the place entered does not draw: Coyote Mine's fire pits, entered from a
  Mojave with the same fire loaded, sounded and lit the room with no flame (player report
  #10966; ours, not the original's). Now a system moves to the root it is next served in,
  without the particles of the place left (`particles::Live::follow`); the particles of an
  effect shader that plays on through the door do the same [design].

### 7.3 Spherical colliders (14 references; built)

The seven snow globes (`clutter\snowglobes\snowglobes_*.nif`, a MISC and a STAT copy
each) have five snow systems each with an `NiPSysSphericalCollider` [observed], whose
fields are the collider's (§6.4) and a `radius` [documented: nif.xml]. Reading
[hypothesis]: a sphere of that radius about the collider object (scaled with it); a
particle crossing its surface either way dies when `die_on_collide`, else is put back on
the surface with the part of its velocity along the normal turned round and multiplied
by `bounce`: the flakes stay in the globe.

Put back how far (2026-12-07, #6192): particles move in world coordinates, so far from
the world's origin an `f32` step is coarse (about 0.004 units at the Goodsprings globe,
x about -62,552). Put back a thousandth of a unit from the glass, a flake could round
onto the wrong side, then leave the globe with no crossing to bounce it; a planar
collider put it back exactly on its plane. Both now put a bounced particle back on the
side it came from by a thousandth of a unit or four `f32` steps at its place,
whichever is larger (`put_back`) [observed: a logged run at that globe, every escape
began on the glass's surface; after the change a placed globe tipped on its side keeps
its snow]. A test runs flakes in a globe placed there, upright and tilted.

Carried (2026-12-21, #9481): a player who grabbed the Goodsprings globe four times and
dropped it left its flakes scattered about the ground outside the glass [observed: player
report R-H94EUFHW, NVForever]. Particles live in the world, each with its colliders where
they were at its birth (`Particle::frame`), so the flakes and their glass stayed behind
while the drawn globe went on [observed in code]. Now, when a placed model moves, the
particles inside a spherical collider of its own go with it: their place, velocity and
colliders are moved and turned as the model was (`particles.rs` `Live::carry_to`), and kept
on the side of the glass and of the base plane they were on, as each frame's rounding far
from the origin would take one through in time (`Collider::keep_side`). A bounce is also
checked against the other colliders in the same step: in the corner of glass and base, the
glass could put a flake back under the base, in a globe standing still too [observed: a
simulation of the two colliders, 2 of 3,000 flakes, none since]. They still fall by
the world's gravity. All other particles stay in the world. In the masters only the snow
globes have such a collider (the count above) [observed]. That the original's flakes keep
inside a carried globe is the owner's and the report's expectation; how they move in it
(at once with the glass, or lagging and swirling) is not known [hypothesis: observer check
9481-snow-globe-carried].

### 7.4 References a script enables (97 references; fixed)

References disabled at the start are drawn by nvf-play when a script enables them
(`script_draw.rs`); their particle systems and add-on nodes did not emit. 11 of the 16
tyre-smoke columns, 23 of the 89 small boulders and 20 of the 36 force-field glows are
among them. They now emit as render streaming's do (`world::spawn_emitters` under the
script-drawn root).

### 7.5 The rising B-29: a script-drawn rig's sequences drive its emitters (2026-10-25)

The B-29 of Volare! (`VMS15RisingPlaneREF` 00105868, `meshesehicles2929_riseanim.nif`)
drew white specks spreading over the whole hillside behind it, building up from the moment
the detonator enabled it, with white blocks along the waterline. What the file holds
[observed: `fnvtool nif decode`]:

- Four sequences: `Right` (0.03 s, loop), `Forward` (9.93 s, once: the rise), `Idle`
  (2.97 s, loop), `Left` (0.17 s, loop), each naming the same 126 controlled blocks.
- 39 box-emitter systems with gravity (a pull down of 450 or 900 units/s², the gravity
  objects turned upside down): 14 drips `wDrip…` whose emitter objects hang under the
  animated `b29Root`, and 25 flings `wFling…` at the waterline, 24 of them with a bomb
  modifier (`delta_v` 675 to 6,750). Rates 60 or 150 a second, 5,000 particles each,
  `fluidsplat01.dds`, blended (`NiAlphaProperty` flags 4333).
- Every emitter and modifier active controller carries a blend interpolator; per sequence,
  `Right`, `Idle` and `Left` give each `EmitterActive` and bomb a lone false (no data), and
  `Forward` turns them on at set times (`wFlingL01` 3.2 to 3.53 s, its bomb 3.2 to 6.8 s;
  the drips 3.53 to 4.27 s, when `b29Root` has risen from z −1200 to about +120).
- Four splash shapes (`WaterSplashL/R`, `WaterRipple`, `waterSplash01`) with material
  alpha 0, faded in and out by `NiAlphaController` keys in `Forward` only.

The plane starts disabled, so `nvf_play::script_draw` draws it (§7.4). Its own systems were
emitted from a holder at the reference, with no rig and no sequence: the first sequence's
keys, read without the lone value as a key, said always on. §6.7 (a drawn model's
sequence drives its emitters, a lone value is a key) needs the emitter beside the rig's
`GroupRig`; a script-drawn rig with named sequences carries a `ScriptDrawnRig` on its rig
root, where `object_anims` builds that `GroupRig`. Now such a model's own systems emit from
the rig root (`particles::script_drawn_rig`; its add-on nodes stay on the holder), so in
`Idle` the plane sprays nothing and in `Forward` the spray comes at its keys' times, the
drips from where `b29Root` is. Smoke `b29-spray-follows-sequence`: the detonator plays `Forward` (#710), the plane emits by it, and `wFlingL01` is born 50 times, its 150 a second for the 0.33 s its keys give [observed 2026-10-25]. Whether the original
shows anything in `Idle` was not checked against the game (no frame of the rise yet).

### 7.6 Left open

- `NiPSysResetOnLoopCtlr` (1 reference, the Lucky 38 reactor, `nvlucky38reactor.nif`): not
  read; its system loops without the reset.
- Placed items' own systems emit lying in the world: the 44 dynamite sticks
  (`dynamite.nif`, a fuse system of 1,000 particles) [hypothesis: whether the game keeps a
  dynamite's fuse unlit until thrown is not known; not changed].
- `nvbouldersm.nif` (89 MSTT, 5,000 particles, stop time 20 s): a rock-slide effect that
  emits from the start; whether the game holds it until a trigger is not known.
- Unchanged from §5: turbulence, spawn on death, the ADDN's particle cap (`DNAM`), the dust
  devils' path. (An emitter moved by its model's sequence: built, §6.7.)
- Exit log: `particles: placed references emitting: <n> of <m> with particle systems, at
  most <k> placed model instances at once`; smoke `placed-particle-smokes` (Gomorrah's
  floor: 45 of 45, 45 instances [observed 2026-10-21]).

### 7.6 A held weapon's systems, switched by the actor's clips (the dynamite's fuse; built 2026-10-23)

- The dynamite's model in the hand (WEAP `WeapNVDynamite` WNAM → STAT `1stPersonDynamite`
  and MODL both `weaponshandgrenadethrow\dynamite.nif`) holds one particle system,
  `##PCloud01` (texture `textures\effects
v\FuseSparks.dds`), below the node
  `##PCloud01-Emitter` at the fuse's end [observed: the file's blocks]. Its own emitter
  controller keeps it on from 0 to 3 s and loops (flags 72), at 25 a second [observed].
- The throw clip drives it by name: `_1stpersongtattackthrow2.kf` (the weapon's DNAM
  attack animation AttackThrow2) has `NiPSysEmitterCtlr` tracks on `##PCloud01` with
  interpolator IDs `BirthRate` (21.6, no keys) and `EmitterActive` (off at 0, on at 1.0 s,
  off at 1.833 s, the clip's `Release` key), a `NiVisController` track on it (shown) and a
  transform track on `##PCloud01-Emitter` (its place in the file) [observed]. The clip's
  `Sound: WPNDynamiteFuseStart` key is at 0.733 s [observed].
- Reading [hypothesis]: the clip's tracks take the place of the model's own controller
  while it plays, as its transform tracks do for the weapon's `##` parts
  (animation.md §9.8): the fuse sparks from the lighting to the release, then the thrown
  model (`dynamitethrown.nif`, its own looping sparks and smoke) carries on. Before
  2026-10-23 a held weapon model's particle systems were not spawned at all: no sparks.
- Built: `anim_play::Clip::emitters` keeps a clip's emitter tracks by system name;
  `Animator::emitter` gives the playing clips' word on one (highest priority, as
  visibility); the player's weapon model, when it has systems, carries a
  `ModelEmitter::held` on its holder, and `player_body::drive_weapon_emitters` switches
  each system on while the seen rig's clips say so (at their birth rate where keyed),
  off otherwise, and off for the rig the camera does not see. Log: `player <view> rig
  weapon particles: ["##PCloud01"] on` / `… off`; smoke `thrown-dynamite`.
- Not built: NPCs' held weapons (`weapons.rs`) emit nothing; placed dynamite still sparks
  lying in the world (§7.5).

### 7.7 The Ultra-Luxe fountain: the system node's scale, gravity decay, drag range (issue #1547, 2026-11-05)

- **The file** [observed: `fnvtool world refs`, `fnvtool nif decode`]. The fountain on the
  Strip is two STAT references placed at **scale 0.5**: ULFountain (0x00165AD1) and
  ULFountainFX (0x0016566E, `architecture\strip\ul_fountainnewfx.nif`), at
  (1176, -222, 1012) in TheStripWorldNew. The FX file has one system, SuperSpray01.
  - The system's **node** is at scale **0.184**. It is world-space, with a box emitter of
    size 0 on the node `SuperSpray01-Emitter` at file height 511.7.
  - The emitter: speed 2,250 (variation 45), radius 2,200 (variation 660), life 9.5 s.
    The particles grow from 0.35 of their size over 6.67 s.
  - Two planar gravity modifiers, axis +z of their objects, strength 225:
    - on `Gravity02`, turned so that +z points almost straight down, no decay;
    - on `Gravity01`, turned so that +z points mostly along file +x, decay 0.001, its
      strength keyed 215–350 over the 26.7 s Idle cycle.
  - One z-axis drag of 6 % with range 200 and range falloff 300, on `Drag01` at file
    height 1,008. Its active keys come from the Idle sequence.
- **What was wrong** (the owner's frames and video of the original, 2026-11-04 and 05,
  private): ours drew a cloud many times too large that rose and blew off to one side. In
  the original, the mist rises along the jet, gathers around its top half and falls back
  around it.
- **Now** [hypothesis, fitted to the owner's video; observer-checks.md item 87]:
  - The **system node's scale** (its own times its parents', `ParticleSystemDef::
    system_scale`) multiplies the emitter's radius and speed and the gravity's
    strength. They are numbers in that node's units.
  - The **reference's scale** (the emitter frame's, `particles::frame_scale`) multiplies
    the speed and the gravity too, so the spray's path is the file's at the reference's
    size. It leaves the drops' radius alone, as §3 already guessed for Gomorrah's fires.
  - A gravity's **decay** weakens it as e^(-decay·d), with d the distance from its object
    in the system's units. Gravity01's sideways pull then dies away near the jet.
  - A drag's **range**: in full within `range` of its object, fading to nothing at
    `range_falloff`, none beyond. A range at the float maximum (the usual value, e.g. the
    grenade smoke's drags) means everywhere. Distances are in the model file's units.
    The fountain's drag then catches the rising mist at the top of the jet.
  - Which units decay and range use, and whether the reference's scale should size the
    drops, were chosen as the combination that looks most like the video. Four were
    tried; with system units for the drag or the reference's scale on the radius, the
    mist floated above the jet or off to its side.
- **Update (#3673, placed smoke at small reference scales):**
  - On Point Lookout's steamboat (`DLC04Steamboat01`, PointLookout.esm), three
    references of `tSmokePillerMesh01` (MSTT `0x00096C7C`,
    `effects\tests\testsmokepillermesh01.nif`) sit at reference scales `0.11`
    (`0x01010F85`) and `0.03` (`0x01010F86`, `0x01010F87`), while the system
    `pSmokePuffs` has node scale `1` and emitter radius `2,447.5` [observed: `fnvtool
    nif decode` and player report on #3673]. The player reported that the puffs
    hid the steamboat. Applying the reference scale to the decoded radius would give
    about `269` and `73` units [hypothesis: original-game comparison pending]. In
    WastelandNV (FalloutNV.esm), 183 of 369 placed
    particle-emitting references are scaled (53 below 0.5), including 9 of 10
    `dlc03fxdarksmoke.nif` at `0.23`–`0.37` vs `0x00137F86` at scale `1` [observed:
    #3673 `fnvtool world refs` survey].
  - The placed-reference radius still follows the fountain rule above (one model
    excepted since #5841, below).
    Observer check 87 tracks the original-game smoke comparison.
- **Update (#5841, 2026-12-13): one model sizes its particles by its reference's scale.**
  - A second player report (TTW 0.9.0 and 0.9.1, Riverboat Landing, Fallout3.esm cell
    `DLC04RiverboatLanding` 0x0A000E13) shows the same three references hiding the
    steamboat behind one cloud wider than the boat [observed: the players' logs and
    screenshots, private].
  - The file's own fields are read as nif.xml names them [observed: `fnvtool nif decode`]:
    `NiPSysGrowFadeModifier` grow time 20 s, fade time 0, base scale 0.08; the box
    emitter's initial radius 2,447.5, radius variation 82.7, life 21 s. The grow/fade
    reading (§3 "Grow and fade") gives 0.08 of the radius at birth and the whole radius
    after 20 s; that is not what inflates the puffs.
  - The radius is. Unscaled, a puff grows to about 2,450 units (half a cell) from an
    emitter placed at 0.03; the file's own plume mesh (9,886 units tall) is drawn at
    the reference's scale, so the puffs no longer fit it. A system node's scale and its
    parents' already size the radius (`system_scale`); a reference's scale is one more
    parent of the same nodes [hypothesis: the original composes the scales the same
    way, as a scene graph does].
  - Turning that on for every placed reference would undo the fountain fit above (the
    Ultra-Luxe fountain's drops at half their #1547 size, Gomorrah's second roof fire
    at 1.2 a fifth larger, the dark smoke at 0.23 to 0.37 and the tyre smoke smaller)
    on a hypothesis. The maintainer's decision of 2026-12-13 on #7791: wait for
    observer check 87 and fix this model alone meanwhile.
  - Now [design, #5841]: placed references of the models in
    `particles::RADIUS_TAKES_REFERENCE_SCALE`, only
    `effects\tests\testsmokepillermesh01.nif`, multiply the radius of the particles
    they give birth to by the reference's scale (`particles::frame_scale`), as the
    grass-fire flames' holders already did (`ModelEmitter::scale_radius_with_holder`,
    set by `ModelEmitter::placed` and `placed_from` from that list). Every other placed
    reference keeps the fountain rule. Riverboat Landing's puffs are born at 260 to 278
    units (scale 0.11) and 71 to 76 (0.03) and drawn at 0.08 of that, growing to it over
    20 s. The log names each such reference's first births: `particles: <ref> <model> at
    scale <k> sizes its particles by it: <system> radius <file> born <radius>, <drawn>
    at <share> of its size` (smoke `ttw-riverboat-landing-smoke`).
  - Settled by observer check 87 (the fountain and FalloutNV.esm's dark smoke) and
    observer check 5841-riverboat-landing-smoke-size (this model in Fallout 3's Point
    Lookout): if the original scales the radius by the reference everywhere, the list
    goes and the rule applies to every placed reference; if not, the list's one entry
    needs another explanation.
  - Grass-fire flames are runtime-spawned effects. Their holders contribute to
    the radius scale and `ModelEmitter::size` divides out that contribution during
    growth and shrink, so the radius keeps the linear growth factor [design, #3673].


### 7.8 External idle KF tracks on animated objects (#2685)

[design, #2685; engine/nvf-assets/src/anim_play.rs::Clip::from_sequence,
particles.rs::ParticleSystemDef::bind_idle; engine/nvforever/src/particles.rs]
ANIO particle systems use the placed-model simulator and sequence-emission representation
(section 6.7). Bind KF system names to that instance's definitions, birth-rate float
channels and on/off bool channels to sequence time, and modifier controller IDs to the
authored modifier names. Inactive emitters and gravity, drag and bomb modifiers are retained with
their authored off default so a KF can enable them. Modifier keys are kept per sequence
for particles born under it. [design, #2685; ParticleSystemDef::bind_idle] External
sequence IDs are allocated from IDs absent from both emission and gravity/drag/bomb
modifier tables; filtering embedded emissions does not renumber their IDs.
Account for a nonzero KF start when converting to the simulator's elapsed sequence time.
Cached particle definitions and other instances remain unchanged. Emitter positions use
named nodes in the attached hierarchy. Particle materials use ordinary RigMaterials
slots only for systems named by the KF and the attachment's idle clock, so SELF_ILLUM, emittance, alpha and UV tracks reach
particle draw meshes too. A held CLAMP final sample retains emitter-off values while
existing particles finish their lifetimes.
[design, #2685; material_anim.rs::RigMaterials::apply] Only driven material members
are written (plus explicit fade/dark behavior and restoration of previously driven
members). Untargeted systems keep the builder's material, and an alpha-only track
preserves normalized emissive brightness, texture transforms and refraction.

[observed: data, main session 2026-11-15, issue #2685, upstream 1790ab94a]
The chamber model `animobjects\hchamberFX.NIF` has five particle systems and the
smoke-strip shapes named by the creature's `WakeUp.kf`; they are absent from its NIFZ
parts. [hypothesis] Visual parity and the exact effect envelope await observer check 212;
no original-game capture or game data was accessed by this implementation session.
