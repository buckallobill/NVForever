# Does a disabled radio station say a scripted conversation?

Priority: P2
Needs: any save in which a radio station's placed reference is disabled; the console
Spec: #10215, [radio.md](../../spec-notes/radio.md) §5

Ours: `StartRadioConversation` on a station whose placed reference is disabled is not
taken: nothing is said, no line's result script runs, and the call is not kept for when the
station is enabled [hypothesis].

**Questions 1 to 3 are answered** (#10955, 2026-12-31; radio.md §5): no effect; it does not
start without a new call; the line is cut and nothing follows. Question 4 is open.

1. Choose a station whose RadioHello line has a result script with a visible effect (a
   quest stage or a variable). Disable its reference, call `StartRadioConversation` on it
   and wait past the length of its lines. Did the effect happen?
2. Enable the reference and wait again without another call. Does the conversation start
   now?
3. Call it on the enabled station, and disable the reference during the first line. Is the
   line cut, and do the later lines' results still run?
4. Stand by a switched-on receiver of a broadcasting station and disable the station's
   reference. Does the receiver go on, and do the station's lines still run their results?
