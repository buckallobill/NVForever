# Quest Pilot walks and talking activators

- [observed in NVForever] In the [#5275 REPCONN trace](https://github.com/LootJunkieAzza/NVForever/issues/5275),
  the intercom at the locked RocketLabTop door spoke for Chris Haversam. Pilot
  ended the walk on the RocketLabMid side because the conversation's actor
  matched Chris. The chain subsequently reached the VMS01 stage-20 check at
  stage 15.
- [design] Dialogue reaches a walk target when its in-world source matches the
  target. The source is the talking activator for a conversation through one
  and the speaking actor for face-to-face dialogue.
- [design] A walk to the speaking actor treats dialogue through a different
  talking activator as an interruption. Pilot handles the dialogue and then
  continues toward the actor, even when the next step answers a conversation.
