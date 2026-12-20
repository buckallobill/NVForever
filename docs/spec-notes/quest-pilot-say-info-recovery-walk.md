# Quest Pilot SayInfo recovery walks

- [observed in NVForever] The #5157 Dam and vault traces report thousands
  of identical stuck findings while SayInfo waits for an unsaid line.
  The same near-zero fallback put was attempted on consecutive frames.
- [design] An arrived or placed SayInfo walk is consumed. Pilot waits for
  speech and keeps the existing greeting and wait policy. A change of
  space or meaningful movement by the speaker or player can start a
  fresh approach with its own recovery budget.
- [design] Measure speaker movement against its actual position, independent of
  the navmesh destination. An initially closed route is checked once per second
  for up to eight checks, with at most one stationary reapproach per step.
  The six-second greeting requires a completed approach within talk distance
  of the live speaker. A recovery placement outside talk distance keeps waiting
  for a route or movement.
- [design] The wait keeps dialogue at the speaker's physical reference open
  when its current line ends, including dialogue through a talking activator.
- [design] A conversation that interrupts the approach from outside talk
  distance pauses the walk. If the conversation ends without the wanted line,
  the player resumes walking even when neither endpoint moved.
- [design] The approach checks arrival by the three-dimensional distance to
  the live speaker in the same space. A speaker on a connected floor outside
  that radius still needs to be approached after the dialogue ends.

[design] If the follower ends outside the three-dimensional talk radius, Pilot
replans once against the live destination. This covers a speaker changing floors
while the player follows a path to its old position.
