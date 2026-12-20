# Quest Pilot scene-watching near a talk target

- [observed in NVForever] The #5187 Birds of a Feather trace shows Gloria
  speaking INFO 0x0012411B during the talk approach. Pilot passed the
  Silver Rush guards 0.94 seconds later and VMS29a reached failure stage 200.
- [design] A peaceful approach can pause for a scene involving its own
  target. A walk excludes its target while that actor is hostile to or
  fighting the player, including from the pause between lines. A combat
  approach excludes the foe it is pursuing. Other nearby qualifying speakers
  can still pause either walk.
- [design] A switch detour checks its own target for hostility and continues to
  exclude the foe inherited from the original walk.
