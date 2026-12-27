# Is a companion's trade line heard, and are the topics back after the trade?

Priority: P3
Needs: a save with a hired companion; a person at the keyboard, or video with sound.
Spec: #10060; docs/design/followers.md §5

The companions' trade lines call OpenTeammateContainer from their begin script and do not end the conversation [observed: the records]. In the original the inventory opens at once with the choice, over the line and the conversation [observed: capture `p58k_companion_trade_10060`, 2026-12-26, Boone, one run without sound or pictures; the job's scripts could not close the inventory].

NVForever now: the line is said, then the inventory opens over the conversation, and closing it brings the companion's topics back [design] (`fnv_game::Game::open_held_container`).

In the original, talk to a companion and choose the trade topic:

1. Is the line heard while the inventory is up (or after it is closed), or never?
2. Close the inventory: are the companion's topics back, or is the conversation over?
