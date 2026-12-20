# How fast does the player drink from a water source, tapped and held?

Priority: P3
Needs: a save beside a water fountain or sink (the Goodsprings fountain, Freeside's pump
after paying); a person at the keyboard; a video, or the HUD's health and rads watched
Spec: #5896, [activators.md](../../spec-notes/activators.md) §9

Ours (since #5896): one sip per press, and no sooner than 1 s after the last; Activate
held on the same water source drinks again every 1 s (`nvf_play::activate::SipPace`,
`SIP_SECONDS`) [hypothesis: the pace]. Before, every press was a whole drink, presses
0.09 s apart each drinking, and holding did nothing [observed: player report
R-HWHRFS88, 0.9.0].

In the original, with a known Health below full and the rads shown:

- hold Activate on the fountain for 10 s: how many sips (the HP and rads steps, or the
  drinking sound's starts), and whether the drinking goes on while held at all;
- tap Activate as fast as possible for 5 s: how many sips;
- whether a line such as "nothing happens" shows after a drink (we show none now).

If the pace differs, change `SIP_SECONDS`; if holding does not drink on, drop the held
path and keep the pace.
