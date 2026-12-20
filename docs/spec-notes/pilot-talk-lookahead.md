# Quest Pilot dialogue lookahead

- [observed in NVForever] In the reported someone-to-watch-over-me run,
  the trigger walk dismissed Andy's force-greet before the following wait
  and move to Andy. The later talk step missed his first-meeting branch.
  [Issue #5254](https://github.com/LootJunkieAzza/NVForever/issues/5254)
- [design] Look past notes and fixed-duration waits when checking whether a
  walk's incoming conversation has a consumer. Preserve the existing
  handoff to talk, wait_talk, or choose. Across a timed wait, a named talk
  must use the greeting speaker.
- [design] Look past moves only for the greeting speaker. Any intervening
  moves must resolve to the same actor, and a subsequent talk must name
  that actor. Other step types and the end of the chain stop the search.
