# Quest Pilot Goodbye choice order

- [observed in NVForever] A previously used Goodbye can stay available as a dimmed choice
  beside scripted Goodbyes. See the [reproduction in issue #5233](https://github.com/LootJunkieAzza/NVForever/issues/5233).
- [design] To leave dialogue, prefer an eligible scriptless Goodbye. Try
  an unvisited scriptless line first, then a dimmed one, before considering
  eligible scripted farewells. Every exit mode waits while there are no
  choices, giving lines and their result scripts time to finish. Explicit
  `end_talk` closes the conversation once choices are offered and none is
  an eligible Goodbye, without choosing another topic.
  Incidental dialogue still uses the existing safeguards and fallback
  choices.
