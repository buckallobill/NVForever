# Quest Pilot fight dialogue

- [observed in NVForever] A force-greet left dialogue open when the pilot
  started its fight with Davison. The fight timed out without firing. See
  [issue #5276](https://github.com/LootJunkieAzza/NVForever/issues/5276).
- [design] During a kill fight, use the dialogue runtime's normal break-off
  operation for a conversation with the target or another speaker. Release
  the attack input on that frame and resume the same fight after the dialogue
  closes. The existing fight deadline and dialogue outside kill fights are
  unaffected.
