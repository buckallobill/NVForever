# What does ITR:OnCornerMessage send, and when?

Priority: P3
Needs: any save; unattended; ITR NVSE 2.3.0 installed (xNVSE 6.4.9).
Spec: #9041, docs/spec-notes/ext-itr.md "ITR:OnCornerMessage".

NVForever sends six arguments on the frame after a corner message is queued: the text, a
type of 0, the icon path (`""` for none), a sound path of `""`, the seconds, and a meta
value of 0, with no calling reference [hypothesis; the shape is from ELMO 1.2.0's handler,
observed]. MessageExAlt's messages are not sent [hypothesis].

In the original, register a handler that prints all six arguments
(`Begin Function {string_var text, int type, string_var icon, string_var sound, float seconds, int meta}`)
and the frame number, then:

1. `MessageEx "probe"`; `MessageExAlt 5 "alt probe"`; a `ShowMessage` of a message record
   with an icon and a display time; pick up an item; complete a quest objective.
2. Report, for each, whether the handler ran, in which frame relative to the call, and the
   six values (in particular what `type` and `meta` hold, whether an empty icon or sound
   is `""` or something else, and whether a sound is ever passed).
3. Whether a duplicate `MessageEx "probe"` run twice in a row is sent twice.
