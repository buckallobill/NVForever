# How does the original game play a self-targeted StartConversation?

Priority: P2
Needs: saves before the rocket-pad speech and the Festus encounter, a person at the keyboard, audio and subtitles
Spec: #8646, [dialogue.md](../../spec-notes/dialogue.md) §5.1

In NVForever, the speaker says the topic's linked lines aloud without holding either
the speaker or the player [design]. A solo PR #8730 run reached the end of
`JasonBrightSpeech1`. A separate run heard a voiced line from Festus.

1. Stay near the rocket pad during the quest sequence and let the end of
   `JasonBrightRocketExodusPACKAGE` (PACK `0x0008D407`) trigger `JasonBrightSpeech1`.
   Record which actors speak, whether the speech proceeds through the linked lines,
   and whether the player can move throughout.
2. Repeat with the player farther from the pad. Record which lines are audible or
   subtitled and whether approaching during the speech changes what is heard.
3. Repeat the observations for Festus (reference `0x00104893`, SCPT `0x00105960`,
   topic `0x0010592B`).
