# Sleeping sandboxers and spontaneous speech

- [observed in NVForever] The source audit found that the social AI used the
  current package type as its sleep check. An actor sleeping under a Sandbox
  package could remain eligible for HELLO, IdleChatter, player-action and combat
  comments, and random conversations.
  [#5545](https://github.com/LootJunkieAzza/NVForever/issues/5545)
- [design] Apply the sleep exclusion when the engine reports an actor lying in
  bed or when the sandbox is in its sleeping phase, as well as the existing
  Sleep-package exclusion. Apply it to greetings, chatter, onlookers, spectator
  reactions and both participants in random conversations. If either participant
  falls asleep while a random conversation is being approached, give up the
  approach before starting the dialogue.

See [Actors who talk on their own](dialogue.md#52-actors-who-talk-on-their-own-fnv_aisocial).
