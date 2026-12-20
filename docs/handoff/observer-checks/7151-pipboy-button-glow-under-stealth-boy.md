# Do the Pip-Boy's lit tab buttons keep their glow under a Stealth Boy?

Priority: P3
Needs: any save with a Stealth Boy in the inventory; a person at the keyboard (the Pip-Boy
up in first person); screenshots.
Spec: #7151, docs/spec-notes/refraction.md §5.

**NVForever now.** Under a Stealth Boy the player's arm and Pip-Boy are drawn refracting,
except the screen, its glare and the tab buttons' glows (STATS, ITEMS, DATA) while the
menus are on the screen: those are drawn plain, so the lit button keeps its glow
(`engine/nvforever/src/stealth_field.rs`, owner choice of 2026-10-23 for the screen,
extended to the glows for #7151) [design]. What the original does with the glows is not
checked [hypothesis].

**Steps in the original.** In first person, use a Stealth Boy, then raise the Pip-Boy and
page through STATS, ITEMS and DATA. Take a screenshot on each page, and one of the same
pages without a Stealth Boy for comparison.

**Report.** Whether the lit tab button glows under the Stealth Boy as it does without it,
or is drawn see-through with the rest of the arm; and whether the screen itself is
see-through.
