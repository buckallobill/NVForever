# GetWindSpeed

[documented] The [GECK wiki entry](https://geckwiki.com/index.php?title=GetWindSpeed)
is the source named by the checked-in catalogue (`schemas/script/functions.json`).
The catalogue describes opcode `0x1093` and condition `147` as reading the current
weather's wind speed from the weather record on a scale from 0.0 to 1.0. The wiki
returned HTTP 403 during this check.

[design] Read the authored `WTHR DATA.wind_speed` byte divided by 255, using the
same conversion as the authored value of JIP weather trait 4. A missing active
weather or wind field reads 0.0.

[hypothesis] During a transition, read the destination weather last published by
the sky. Outgoing wind, fade progress, pending weather requests and JIP trait
overrides do not affect the result. Original-game transition and override
behavior remain unmeasured for GetWindSpeed.
