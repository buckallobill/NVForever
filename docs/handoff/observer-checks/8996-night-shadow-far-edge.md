# How do the moonlit shadows end with distance in the original, at a line or in a fade?

Priority: P3
Needs: a person at the keyboard; screenshots or a short video; a save on the Strip, any
character, at about 22:00 (`set GameHour to 22`)
Spec: #8996, [graphics-enhanced.md](../../design/graphics-enhanced.md), "By night and at the horizon"

NVForever's moon casts one shadow cascade out to 3,000 units (#1369). Until #8996 it ended
in a hard line there, which slid across building facades as the camera moved [observed:
#8996, the Strip at 22:00 between The Tops and Gomorrah]. Since #8996 the cascade fades to
unshadowed over its outer fifth, 2,400 to 3,000 units [engineering choice; nothing known of
the original's rule: hypothesis]. By day the last cascade still ends at its far bound, where
the terrain's shadow-height map takes over.

1. On the Strip at 22:00, walk slowly toward and away from a lit facade 2,000-4,000 units
   off (The Tops or Gomorrah from the far end of the Strip), with a lamp post or a sign
   casting a moon shadow on it. Record a short video or a screenshot every few steps.
2. The same by day (12:00) at the same place, for comparison.
3. Note the shadow settings the run used (the launcher's options and `FalloutPrefs.ini`).

Report:
- whether the original's night shadows end in a visible line, fade out, or do not reach that
  far at all, and at roughly what distance;
- the same for the day's shadows;
- the shadow settings the run used.
