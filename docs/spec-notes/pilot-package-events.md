# Quest Pilot package events

- [design] Campaign package steps use the event names accepted by the headless
  runner. Start waits for the named package to be selected, Change for it to
  be left, and Done and End for its goal or departure. Earlier selections
  count so the pilot can advance without replaying an event.
- [design] End retains case-insensitive spelling in the pilot. The timeout
  fallback passes lowercase `end` to the headless runner.
- The event mapping comes from `Action::Package` in the headless runner.
  Package selection and goal completion follow `Game::set_package` and
  `Game::package_goal_met`. The pilot retains its escort and timeout fallback.
