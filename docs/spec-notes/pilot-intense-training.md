# Quest Pilot Intense Training

- [observed in NVForever] Automatic level-up took Intense Training and
  left the bonus SPECIAL page open until the menu watchdog closed it.
  See [issue #5269](https://github.com/LootJunkieAzza/NVForever/issues/5269).
- [design] When automatic level-up opens the one-point SPECIAL bonus
  page, assign the point to the first attribute below ten and confirm
  through the normal Done path. If all attributes are capped, confirm
  without changing the sheet. Ordinary chargen and other level-ups keep
  their existing handling.
- [design] Apply the menu lookahead to the bonus SPECIAL page before confirming it, so a coming menu step can handle it.
