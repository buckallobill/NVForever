# Spec notes: what an explosion looks like (effect models, screen effect)

Clean-room description in plain language. Tags as in CLAUDE.md: **[documented]** cites a
public source, **[observed]** was measured on the owner's install, **[hypothesis]** needs
verification, **[design]** is our choice where the game's rule is not known.

An explosion (EXPL) is drawn with the game's own files: its model (`MODL`), its light,
the impact of its impact data set on what it went off against, and its image space
modifier. Nothing here is authored by us; the work is playing what those files hold.
Code: `engine/nvforever/src/shot_fx.rs` (spawning), `engine/nvf-assets/src/model.rs`
(`effect_clip`, `Rig::effect`), `engine/nvf-assets/src/particles.rs` and
`engine/nvforever/src/particles.rs` (particle systems), `engine/nvforever/src/imagespace.rs`
(`ScreenModifiers::play`). Particles in general: particles.md; modifiers: image-modifiers.md.

## 1. What the files hold [observed, `fnvtool nif decode` over `Fallout - Meshes.bsa`, 2026-10-19]

Survey of the 76 files under `meshes\effects\` whose names hold "explosion", "impact" or
"muzzleflash":

- **Explosion models** (22 of them) carry a `NiControllerManager` with one sequence,
  `SpecialIdle_AreaEffect`, cycle type 2 (clamp), stop time from 1.67 s
  (`fxexplosionplasma.nif`) to 19.2 s (`fxravenrockexplosion01.nif`); 5.03 s for the frag
  grenade (`explosiongrenadefrag.nif`), 4.5 s for the missile (`explosiongenericl01.nif`),
  12.33 s for the nukes (`explosionlarge01.nif`, `explosionbigfiry.nif`). Every
  controller in them has the "manager controlled" flag (flags 108 or 104). What the
  sequences drive, by controller type: particle emitters (`NiPSysEmitterCtlr`) and
  modifier switches (`NiPSysModifierActiveCtlr`) in all; in 15 also node transforms
  (`NiTransformController`: the fireball and shock-wave meshes grow and move), alpha
  (`NiAlphaController`), texture scrolling (`NiTextureTransformController`),
  visibility (`NiVisController`), glow (`NiMaterialColorController` with target colour
  3, TC_SELF_ILLUM [documented: nif.xml MaterialColor], and
  `BSMaterialEmittanceMultController`), and a heat-haze strength
  (`BSRefractionStrengthController`, 11 files).
- The frag grenade's own model (`explosiongrenadefrag.nif`, also the 40 mm grenade's and
  the frag mines') holds particle systems only: flash, long sparks, smoke (a fireball:
  orange to grey over its life, radius 256 ± 64) and shrapnel. Its sequence bursts their
  emitters at time 0 and switches the smoke's three drag modifiers off at 0.33 s.
- **Impact models** hold no sequence. Their controllers stand alone on nodes and
  properties, and none has the Active flag: flags 69 = bit 0 (AnimType "APP_INIT"),
  cycle type 2 (clamp) [documented: nif.xml TimeControllerFlags]. 59 transform, 25
  alpha, 24 emitter controllers over 27 files.
  `impactexplosiondirt.nif` (the explosion data set's dirt impact): two debris-textured
  cone meshes `FastMesh01`/`FastMesh02` that sink 50 units and grow to 1.9–2.6 times
  their size over 0.33 s, and a third, `FastMesh03`, doing the same from 0.133 s to
  0.467 s; `FastMesh02` and `FastMesh03` store material alpha 0 and fade in over
  0.03 s, hold, and fade out by 0.30 s and 0.43 s; a debris particle system bursting
  for 0.17 s with a bomb modifier switched off at 0.2 s.
- **Muzzle flash models** (13): `NiTextureTransformController`s and
  `NiTransformController`s with flags 72 (active, loop).

## 2. Playing a model as an effect

- **The effect clip** (`nvf_assets::model::effect_clip`): the model's `Idle` sequence,
  else a `SpecialIdle…` one, plus every controller of the file that has no "manager
  controlled" flag, whether or not it has the Active flag: transform, visibility,
  alpha, texture scroll, self-illumination colour and emittance multiplier. It is
  played once from when the effect appears, clamped at its end.
- **Inactive controllers are played** [hypothesis]: an impact model's shapes that store
  alpha 0 (`FastMesh02`, `FastMesh03`) are seen only through their alpha controllers,
  and none of those controllers has the Active flag, so the game must start them when
  it shows the effect. Placed world objects still play only active ones (nif.md §6).
- **A controller's time is the effect's time from 0** [hypothesis], brought into its
  start and stop times by its cycle type (clamped: the first key holds until the start
  time): `FastMesh03`'s controller and keys start at 0.133 s, after `FastMesh01`'s at
  0 s, which reads as a second splash after the first. Read with the start time added
  (start + time), as the scrolling smoke was before, both splashes would play together.
  `nvf_assets::anim_play::OwnCycle::time`; it changes nothing for the controllers
  surveyed in nif.md §6, whose start times are 0.
- Transform and visibility tracks of stand-alone controllers are sampled at the clip's
  own time; their keys span their controllers' start and stop times, so this equals
  clamping each to its own times. A looping one (the muzzle flashes') plays once.
- **How long the model stays** [hypothesis]: an explosion's model stays for its clip's
  length (5.03 s for the frag grenade), else 5 s [design]; its particles live on in the
  world (particles.md §2). An impact's model stays for its IPCT's effect duration
  [documented: xEdit IPCT "Effect - Duration"], one whose puff comes from add-on nodes for
  its own animation's length [observed: p97b_impact_dirt_still_10052 and two more jobs,
  particles.md §2].
- **Not played**: `NiGeomMorpherController` (`explosionsplash.nif`). Played since
  2026-10-20 (particles.md §6): `NiPSysGravityStrengthCtlr`, `NiPSysEmitterSpeedCtlr`,
  `NiPSysEmitterInitialRadiusCtlr` and the other emitter float controllers, keyed birth
  rates, the bomb modifier, planar colliders.

## 3. Particle modifiers switched on and off

- `NiPSysModifierActiveCtlr` [documented: nif.xml]: names a modifier of its particle
  system (`modifier_name`) and carries a bool interpolator; under a sequence the
  interpolator is a blend one and the sequence's controlled block (controller ID = the
  modifier's name) gives the keys [observed: `explosiongrenadefrag.nif`].
- Reading [hypothesis]: the keys are on the emitter's time, as the emitter's own on/off
  keys are; a particle feels a gravity or drag modifier while the emitter it came from
  is at an "on" time (`nvf_assets::particles::ModifierActive`). For the frag grenade's
  fireball this is drag for its first 0.33 s, then free flight.

## 4. The smoke's fade [observed, 2026-10-19]

The owner found the frag smoke fading too soon (owner-review.md, playtest list 5
item 10): its simple colour modifier has fade-in 0.01 and fade-out 0.15. Over all 406
`BSPSysSimpleColorModifier`s of the `effects` and `mps` meshes, fade-out is never below
fade-in when it is above 0, and pairs such as (0.5, 0.51), (0.2, 0.21) and (0.05, 0.05)
are common (12, 11 and 71 of them). That fits fade-out being the point of the life
where the fade starts, as particles.md §2 reads it; read as "the last share of the
life", (0.5, 0.51) would fade in over the first half and out over an overlapping last
half. So the 15 % stays: the frag fireball is opaque only briefly and thins out for the
rest of its 2.8 s, by its data.

## 5. The image space modifier

- EXPL `MNAM` is the image space modifier and `DATA` holds the image-space radius
  [documented: xEdit EXPL; combat-data.md §1.4]. "IS Radius: Radius of the area that will
  see the ImageSpace effect"; "IS Mod: The ImageSpace Modifier that plays when explosion
  occurs" [documented: GECK wiki Explosion].
- In FalloutNV.esm [observed, `fnvtool combat form` over the 154 EXPLs]: 97 name a
  modifier, most `0x00019CED` (43) and `0x0001512D` (26, the nukes); the IS radius is
  mostly twice the blast radius (frag grenade 1800 against 900, missile 2000 against
  1000); 2 with a modifier have IS radius 0. 130 have "Ignore Image Space Swap".
- Rule here: when the eye (the player camera) is within the IS radius of the point, the
  modifier plays once from the start, at full strength [hypothesis: no fall-off with
  distance; the record has no field for one], through the same player as scripts'
  modifiers (image-modifiers.md §3–§5). A record that is not animatable is not shown
  [design: it would stay until removed]. A second explosion restarts it.
- "Ignore Image Space Swap" — "Overrides close proximity explosion optimization (which
  removes the blinding flash from explosions)" [documented: GECK wiki Explosion]. What the
  swap is is not known; not used.

## 6. Not built, open

- Spawn on death. Impact decals (scorch marks, bullet holes) are built: impact-decals.md.
  Mesh emitters, the bomb modifier and particle colliders are built since 2026-10-20
  (particles.md §6).
- Everything in §2–§5 tagged hypothesis is checked only against how it looks; to compare
  with frames of the game: a frag grenade and a missile going off at a known distance and
  hour (compare-frames rules in owner-review.md).

## 7. Heat haze (refraction) [2026-10-20]

The owner saw the Incinerator's fire burst as "an untextured dome shape that expands".

- **The file** [observed, `fnvtool nif decode` of `meshes\dlc03\effects\dlc03flamerexplosion.nif`,
  the model of EXPLs `NVIncineratorFireBurst` and `DLC03FlamerFireBurst`]: under its root a
  billboard node `Refract` with one shape `Refract:0` (a `BSShaderPPLightingProperty` with
  shader flags 0x82018101: bits 15 "Refraction" and 16 "Fire_Refraction" [documented:
  nif.xml BSShaderFlags], refraction strength 0.0556, fire period 10, textures
  `FXPartTinyGlowy.dds` and `FXNormalDistort_n.dds`, no `NiAlphaProperty`); a billboard
  `Core` (an additive glow, stored alpha 0, faded in and out by its alpha controller);
  add-on nodes `AddOnNode00` (ADDN MPSFireMed01, the flames) and `AddOnNode35`
  (MPSSmokeSmall01). Its sequence grows `Refract` and `Core` (transform tracks), shows
  `Refract` for 0.3 s (visibility keys), and keys the refraction strength 0.056 → 0.156 at
  0.033 s → 0.056 at 0.23 s (`BSRefractionStrengthController` on the shape's shader
  property).
- Drawn as an ordinary lit shape, `Refract:0` is opaque and shows its glow texture as a
  grey dome over the flames: the owner's report.
- **Census** [observed, 2026-10-20]: of the 257 models that PROJ (model, muzzle flash),
  EXPL, IPCT and ADDN records of FalloutNV.esm and the add-on plugins name, 31 have a
  shape with the Refraction flag, all on `BSShaderPPLightingProperty` (28 with Fire
  Refraction too, 28 with a refraction strength controller): explosion shells of the
  missile (`explosiongenericl01.nif`), the nukes (`explosionlarge01.nif`,
  `explosionbigfiry.nif`), the gas trap and flamer crit burst (`fxgastrapblast.nif`), the
  Nuka grenade, the Gauss rifle (`dlcanchgaussexplosion01.nif`), the orbital strike. Outside
  weapons, Mister Handy's jet (`creatures\mistergutsy\fxmrhandyjetaddon.nif`) has three
  refracting cloud meshes whose diffuse is plain white (`FXWHITE.dds`) and whose normal map
  is flat (`FXFlatNormal_n.dds`), strength 0.04.
- **Rule** [hypothesis]: a shape with the Refraction flag is not drawn as a surface; it
  shows what lies behind it shifted on the screen by its normal (normal map applied) in
  view space times its refraction strength, in screen UV (since 2026-10-25 times 0.1
  as well: refraction.md §6). Reasons: the jet's white,
  flat-normal clouds only make sense as distortion, and with a flat normal map the bend
  must come from the mesh's own normals; a strength of 0.05 as a share of the screen is a
  visible but small shift. The diffuse texture is not used. Fire Refraction (bit 16) and
  the fire period are not used: what they change is not known (perhaps a scroll of the
  normal map; `BSRefractionFirePeriodController` exists in 13 files).
- Built (`nvf_assets::nif_material`, "Refraction"): drawn after the opaque pass from
  Bevy's copy of it, as the water is; no depth written, so the flames and smoke inside
  the shell show; nothing drawn into shadow maps. Particles and blended shapes are drawn
  later and are not bent by it. The strength keys play with the effect clip
  (`MaterialTarget::Refraction`), and placed objects' free strength controllers too.
- Checked by eye only (smoke `incinerator-heat-haze`, frames 0.1–2 s after the burst):
  flames and smoke, no dome. Not compared with game frames.

## 8. Audit of weapon effect models [2026-10-20]

The census in §7 also listed, per model, what the engine reads or plays [observed,
script over `fnvtool nif decode`; supported types taken from the code of
`nvf_assets::particles`, `model.rs` effect clips and `material_anim.rs`]:

| Gap | Models | Examples | Where |
|---|---|---|---|
| Refraction shells drawn as solid shapes | 31 | Incinerator, missile, nukes, Gauss | fixed here (§7) |
| `NiPSysMeshEmitter`: systems not drawn | 21 | `fxexplosionplasma.nif`, `fxgastrapblast.nif`, `explosionfiresmall01.nif` | particles session |
| `BSStripParticleSystem` + `BSPSysStripUpdateModifier` | 2 | `projectiles\flamerflame01.nif` (every flamer), Cleansing Flame | particles session |
| `NiPSysEmitterSpeedCtlr`, `NiPSysGravityStrengthCtlr`, `NiPSysEmitterInitialRadiusCtlr`, declination/planar angle controllers | 11, 8, 4, 1, 1 | `bloodspraylimb01.nif`, `explosiongenericl01.nif` | particles session |
| `NiPSysBombModifier`; `NiPSysColliderManager`/`NiPSysPlanarCollider` | 8; 4 | `impactexplosiondirt.nif`, laser projectiles | particles session |
| Impact decals (IPCT DODT, texture sets) | all impacts | flamer scorch, bullet holes | built: impact-decals.md (claude/impact-decals) |
| NPCs' muzzle flashes at the shot's start, unturned | — | every NPC gun | NPC muzzle session |
| Model files absent from the data | 2 | `sonicredprojectile01.nif`, `sonicredmuzzleflash01.nif` (Old World Blues) | the game's data |
| Texture absent | 1 | `nvdlc04flashbanggrenade_n.dds` | the game's data |

Texture paths written absolute in five Old World Blues projectiles and a Honest Hearts
muzzle flash (`d:\projects\fallout\game\data\textures\...`) resolve: `fnv_vfs::texture_path`
keeps what follows `\textures\`.

## 9. Unlit cards without an alpha property [2026-10-20]

The owner saw the Fat Man leave "a white mushroom cloud shape" behind.

- **The file** [observed, `fnvtool nif decode` of `meshes\effects\explosionlarge01.nif`, the
  model of `FatManNukeExplosion`, also of `SatcomNukeExplosion`, `vHDHooverDamExplosion` and
  others]: a billboard `SmokeGeo` with one shape `SmokeGeo:0`, a mushroom-cloud card
  (`FXNukeCloud02.dds`) under a `BSShaderNoLightingProperty` with shader flags 0x82080148
  (bits 3 "Vertex_Alpha" and 19 "Dynamic_Alpha" among them [documented: nif.xml
  BSShaderFlags]), a `NiMaterialProperty` with alpha 0, and no `NiAlphaProperty`. The
  sequence shows `SmokeGeo` until 4.97 s and keys its alpha 0 until 1.3 s, 0.99 at 1.77 s,
  0.96 at 3.8 s, 0 at 4.9 s.
- Without an `NiAlphaProperty` the shape was drawn opaque, so the alpha keys did nothing
  and the card stood whole from the burst until 4.97 s.
- **Census** [observed]: of the 257 weapon effect models only two shapes have an unlit
  shader with Dynamic_Alpha and no `NiAlphaProperty`: `SmokeGeo:0` and `WhiteBG:0` of
  `explosionincendiarygrenade.nif`, and alpha tracks fade both from a stored alpha of 0.
  In the base mesh archives 29 more shapes have such a shader without the property
  (Lucky 38's light glows, `terminal01.nif`'s screen and keyboard, Mr. House's screens,
  the Purity tank fog); no clip drives their alpha.
- **Rule** [hypothesis]: an unlit shape with Dynamic_Alpha whose alpha a clip of its model
  drives is drawn blended (source alpha, inverse source alpha); the others stay opaque as
  they were checked against the owner's frames. Reading: a fade keyed from 0 to 1 and
  back only means something if the shape blends.
- Smoke `fatman-mushroom`: frames before, during and after the card's time.
- The Fat Man file's mesh emitters emit from two hidden mushroom-shaped meshes
  (`pCloudSkyEmit01:0`, `pCloudGroundEmit02:0`, Hidden flag set, no texture); they are
  never drawn (§8: mesh emitters belong to the particles session).

## 10. Orientation [2026-10-24, ESM audit gap 28]

An EXPL with DATA flag 1 "Always Uses World Orientation" [documented: xEdit EXPL] stands upright (112 of the masters' 225
EXPL, the missile's and the Fat Man's among them [observed]); one without it (the frag
grenade's, the 40mm grenade's) has its model's +z along the normal of the ground under
the blast when there is ground within reach [hypothesis: that the other orientation is
the surface's, the audit's reading of the flag, and that the ground below stands for
the surface hit; a wall hit still gives the floor's normal]. Log at exit: `shot fx: N
explosions turned to the ground under them, M upright` (smoke
`explosion-ground-orientation`, `missile-explosion`).

**Placed by a script** (`ref.PlaceAtMe <EXPL>`, #10059): the model takes the rotation of the
reference it is placed at, as any other object placed that way does, and not the ground's
normal [hypothesis: nothing documents it for explosions; one marker's angle fits only
that]. The case: Megaton's explosion, seen from Tenpenny Tower's balcony.
`fxmegatonnuke01.nif` is nearly flat, up to 12,000 units wide along x and mostly under
4,000 along y; its marker `DemoNukeMarker` is turned 55.9° and the direction from the
balcony to it is 55.8°, so the marker turns the cloud's face to the player [observed: TTW's
records and the model, fnvtool]. "Always Uses World Orientation" still stands upright, with
no turn [documented: the flag's name; hypothesis: that it also overrides the marker].

- A reference with all three angles 0 has no rotation to give: its blast follows the
  ground as before [design].
- At the player only the heading counts, as for everything placed at it.
- A blast of a hit, a mine, a charge or a destructible's stage has no such reference and
  is unchanged. So is a co-op guest's quest weapon's, which the host places by itself (the
  request carries a point only) [design].
- Co-op: the angles go with the blast to the other games (optional wire feature 10059). A
  game without the feature gets the blast without them and draws it upright, as before.

Log: `shot fx: explosion <name> turned (x, y, z) deg as the reference it was placed at`
(smoke `ttw-megaton-explosion-turn`; observer check 10059-placed-explosion-turn).

**The original's Megaton cloud** [observed: p83a_megaton_from_the_balcony_10059, TTW, the
explosion placed by script at its marker, seen from Tenpenny Tower's balcony, pictures 1,280
wide, sizes by eye to 10 to 20 pixels]:

| After the blast | Cap's width | Look |
|---|---|---|
| 3 s | 140 | a white and yellow fireball, dust at its foot |
| 9 s | 265 | a burning cap on a pillar of fire |
| 15 s | 385 | grey-brown, fire only in patches |
| 30 s | 540 | dark grey |
| 45 s | 640 | the same, wider and softer |

A ring of dust runs along the ground across the whole picture from 9 s on.

## 11. Size: the model is scaled to the blast radius [2026-12-27, #10168]

The size of an explosion's model goes with the EXPL record's radius [observed:
p95a_explosion_size_by_radius_10168, p95b_explosion_size_in_the_air_10168]. Two pairs of
records that share a model were set off in the air against the sky, three rounds each:

| Pair | Ratio of the widths seen | By the rule |
|---|---|---|
| `GrenadeFragExplosion` / `MineNVPowderChargeExplosion` | 4.8 | 4.7 |
| `MissileExplosion` / `MissExplosionSmall` | 7.6 | 7.8 |

The smaller of each pair, set off nearer by the rule's factor, looked as wide as the larger one
(243 against 227 pixels, 346 against 350). Smoke has soft edges and a different shape each time:
single rounds of the first pair range from 4.2 to 5.5. Only the visible width was measured, not
the damage or the push.

- [observed: the original with TTW, #10168] Megaton's cloud, seen from Tenpenny Tower, is
  about nine times as wide 9 s after the blast as the model drawn at its file's size.
- [observed: `fnvtool nif decode`, #10168] 38 of the 46 models explosions use have an empty
  node `BlastRadiusNode`. For several of them the record's blast radius is the node's
  distance from the model's origin, as if the model was made at the size of its blast.
- **Rule**: an explosion's model is drawn at its record's radius over the distance of its
  `BlastRadiusNode` from the model's origin (the nodes above it included).
  - That the node's distance is what the radius is divided by [observed: the original,
    `p95b_explosion_size_in_the_air_10168` and `p121a_mini_nuke_size_10168`, beside
    NVForever from the same place, view, hour and weather, 2026-12-27]. Two models, set
    off 3,000 units away; widths in pixels of a 1,280-wide picture, by eye, about ±15:

    | Explosion, moment | Original | At the file's size | By the rule |
    |---|---|---|---|
    | `MissileExplosion`, fireball at 0.3 s | 315, 336, 399 | about 130 | about 320 |
    | `FatManNukeExplosion`, ring of dust at 1.0 s | about 740 | about 300 | about 720 |
    | `FatManNukeExplosion`, fireball at 2 s | 297, 281, 280 | about 110 | about 250 |

    Open: the mini nuke's fireball is still about a tenth narrower than the original's.
  - A model without the node, and a record with radius 0, stay at the file's size
    [hypothesis]. A node within one unit of the origin counts as none [design]. In code the
    rule is one function, `shot_fx::blast_scale`.
- What takes the scale: the meshes and the clip's movement (the holder's scale), and the
  particle systems, the model's own and its add-on nodes': where they start, their speed
  and gravity (as for any scaled emitter, particles.md §7.7), and for these effects also
  their radius, the push and reach of their bombs and the distance they fade out over
  towards a surface behind them (nif.md §6 "Soft intersections", held to the same longest
  fade) [hypothesis: all of it scales alike]. Effects of one model at different sizes each
  have a particle system of their own, as a system has one material.
  The number of particles stays the same, so a larger blast covers more of the screen for
  the same count.
- A stump's or gore effect (dismemberment.md §5) is an explosion too and follows the rule,
  its spray from the bone as well.
- What does not: the EXPL's own light, whose radius is the LIGH record's; the heat haze's
  strength, a share of the screen (§7); the water surface thrown up, which is our choice of
  model and not the record's; a radius changed by a perk or a script, which changes whom
  the blast reaches, not what is drawn [design].
- A placed reference's scale still leaves its particles' radius alone (particles.md §7.7,
  #3673): that question is separate and stays open.
- Co-op: nothing on the wire; each game reads its own record and model.

Log, once per explosion and model: `shot fx: explosion <name> drawn at <k> times the size of
<model>, by its blast radius` (smokes `ttw-megaton-explosion-turn`,
`explosion-ground-orientation`; observer check 10168-explosion-size).
