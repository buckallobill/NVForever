# Interior window beams

The experimental interior light beams row ([#4698](https://github.com/LootJunkieAzza/NVForever/issues/4698))
replaces qualifying window ray cards with depth-tested shafts. High can be selected during
play. Off is the default in every preset.

## Which shapes qualify

- The placed reference lives in an interior. The shape is unlit, uses additive blending,
  and sets External Emittance. The census matches the drawn shape by its NIF block
  number, including when shape names repeat or are empty.
- Its XEMI resolves to a region whose most likely weather has more sunlight at noon than
  at midnight. Light-backed XEMI, inverted daylight and unresolved sources leave their
  shapes as they are. This is a selection heuristic [design]. The renderer's existing
  emittance path still sets each card's colour. [External emittance and Saloon ray data](../spec-notes/world.md#8-interior-lighting-and-lights)
- The fit takes the common direction of the edges along which the vertex alpha changes.
  The fit uses the renderer's vertex-alpha rule. The alpha-weighted centre must give a
  clear bright end. If either end has a section thinner than a tenth of that end's
  widest side, the fit rejects it as a flat patch. A beam must be at least 1.5 times
  its mean width in length [design].
- A set of cards with separate clusters can describe several shafts. The fit groups
  connected cards by the distance between their centres across the beam, excluding the
  wide cards that cover the whole section. The result is capped at six shafts per shape.
  A single fitted volume is reported when there are fewer than two groups [design].

## Inspecting a cell

In a debug or `dev-aids` build, set `NVF_PLAY_DEBUG_ROOM_BEAM_CENSUS=1` and enter an
interior such as `GSProspectorSaloonInterior`. After a short stretch with no new ray
shapes, the log lists the cell's candidates, shafts and rejection reasons. The debug
log adds the block and fitted position, axis and length of each candidate. The census
does not install systems or read ray meshes while the switch is off. Release builds
without `dev-aids` omit the census.

Three more aids in the same builds tune the look without a rebuild:
`NVF_PLAY_DEBUG_ROOM_BEAM_START_FADE=<0..0.9>` replaces the start fade's share of the
shaft length (0.25; 0 turns the fade off), `NVF_PLAY_DEBUG_ROOM_BEAM_PEAK=<value>`
replaces the peak display addition (0.20; held to 0..4), and
`NVF_PLAY_DEBUG_ROOM_BEAM_NEAR_FADE=<units>` replaces the distance from the eye over which
the shafts fade in (96; held to 0..4096; 0 turns the near fade off). Values outside the range
are held to it; text that is not a number leaves the default. They are read once at start,
which logs one `room beam: dev aids` line when any of them is set. Release builds without
`dev-aids` do not read them.

This slice covers static shapes streamed with the cell. Rigged, posed, morphing and
billboard shapes stay outside the census. Later slices will cover script-drawn rays
and additional shape families.

## Rendering on High

The replacement uses the approved prototype look [design]. It draws separate shafts
when the fit finds them, with peak strength 0.20 and no per-shaft boost. From each shape
it reads the original card's weather-driven colour. It mixes 30% of the ambient hue at
the same luminance, limits the phase gain to 1.6, and fades in over the first 96 units
from the eye. A prism's narrow half-width is at least 35% of its wide half-width.
Each model's fit is made on a worker (the async compute pool) the first time one of its
cards is seen on High; until it lands that model's cards stay the original cards, so no frame
shows neither a card nor its shaft, or both [design]. Finished fits, and models that gave no
shapes or could not be read, are kept for the session across room changes (a new mount of the
game's files drops them). With the row Off nothing is read or fitted.
The camera picks the nearest shapes that fit within 48 shafts. Very faint sources
below one display step at peak strength keep their cards.

**Start fade.** Each shaft's density rises from zero at its bright end to full over the
first quarter of its length (`START_FADE` = 0.25, a smoothstep of the distance along the
axis), and is unchanged from there on [design]. The reason is where the game puts the ray
models: the census positions show some of them loosely placed. In a Goodsprings house two
ray models have their bright ends on the wall above the window, against the ceiling, their
axes pointing down and into the room; in the Prospector Saloon one sits beside a window
under a wall lamp. A shaft is densest at its
bright end, so without the fade those placements give a bright smear on the ceiling,
"horns" rising from the window top, and detached patches where the wall cuts off a shaft's
start. Our reading of why the original does not show this is that its cards are faint and
additive, so their brightest edge lying against a wall or ceiling adds little that stands
out [hypothesis]. A start fade of 0 gives the earlier picture exactly.

The first pass sums optical depth in a floating-point target. A five-point
Gauss-Legendre rule integrates the smooth density profile along each ray, clipped to
the prism and to scene depth. The density is a polynomial of degree nine along a ray,
which that rule integrates exactly, and the five-point rule is used only outside both
fades; inside the start fade or the near fade a smoothstep makes it degree twelve
(fifteen inside both), so the ray is split where each fade ends and every part inside
either fade takes an eight-point rule, exact to degree fifteen [design]. The CPU mirror in
room_beam.rs's tests checks both against a fine sum, on rays through either fade and both.
At MSAA edges the shader uses the nearest and farthest depth samples, each held to where the
ray leaves the prism (a cleared sample or a wall past the shaft counts as that exit), and mixes
the two integrals by how many samples lie nearer than their middle; when even the nearest
sample is past the exit the second integral is skipped. The second pass applies a single
bound, `(1 - exp(-tau)) / (1 - exp(-1))`, before adding the result to the main HDR image.
The default look follows the display addition used for the ray cards. Physical lighting
adds in linear light.

While the row is High the main view is drawn in HDR everywhere, outdoors as well as
indoors [design]: the shafts are composed into the fp16 picture, and keeping the picture
format for the whole session spares a camera reconfiguration and pipeline specialisation at
every door (graphics.rs `apply`). Switching the row to Off drops that demand; the view is then
HDR only when another row asks for it. A pass that runs only on an HDR view (subsurface
scattering's screen pass, sss/screen.rs) therefore also runs outdoors while the row is High.

The main camera alone can request these passes. Near first-person depth keeps the
beams behind the held weapon and arms. The original cards stay visible while the
pipelines compile. With both pipelines and depth ready, the main camera's transparent
phase skips the replaced cards for that frame. A shaft draws only when its card was
in that phase. Other views and gameplay visibility continue to use the original
entities. Pipelines and GPU buffers are prepared only for a view that requests shafts.
Low quality, fog integration, broader room tests and cost tuning are follow-ups.
