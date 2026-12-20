# Quest Pilot object-hit trigger input

- [observed in NVForever] In the [#5156 Classic Inspiration trace](https://github.com/LootJunkieAzza/NVForever/issues/5156),
  the camera took one photo and then held the trigger through the 20-second
  miss window at Bison Steve and Sunset Sarsaparilla. Other initial photos
  ran their target scripts, so the hit-script path could succeed.
- [design] For an object-hit attempt, Pilot waits for the existing aim settle
  delay and the selected weapon. A semi-automatic gets a press followed by
  a release and waits for the combat cycle to be ready before pressing again.
  An automatic keeps the trigger held across spin-up and recovery.
