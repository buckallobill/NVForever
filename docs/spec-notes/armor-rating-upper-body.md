# GetArmorRatingUpperBody

[documented] The [checked-in function catalogue](https://github.com/LootJunkieAzza/NVForever/blob/a7f5fb5285e0/schemas/script/functions.json)
entry linked to [GetArmorRatingUpperBody](https://geckwiki.com/index.php?title=GetArmorRatingUpperBody)
reads: “Returns the weight class of the calling actor's equipped upper-body
armor: 0 none, 1 light, 2 medium or heavy.” Its opcode is 0x1112 and its condition
index is 274. The GECK wiki page was unavailable to verify directly.

[hypothesis] Use the equipped armour whose effective slots include the Upper
Body bit (1 << 2), as the runtime's existing torso lookup does. An empty torso
slot returns 0 even if accessories or head armour are equipped. If more than one
equipped entry covers the torso, use the first matching entry in equipment order.
