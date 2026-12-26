# Does a loose item set off a pressure plate, a bear trap and a tripwire?

Priority: P3
Needs: the window in front (grab key); any save; the console
Spec: #10030, #9035, [traps.md](../../spec-notes/traps.md) §1.1

In NVForever a loose item that comes into the trigger volume of any of the three sets it
off, with the item as the action reference [hypothesis]; one already lying in the volume
when the cell loads does not [design]. A Tale of Two Wastelands room seems built on drums
falling on a plate, which is the only hint.

With the player standing clear of the trap throughout:

- **Bear trap**, south of Goodsprings (`0x0015834D`): carry a light item (a bottle, a
  cleaner box) over it with the grab key and let go from about 15, 40 and 100 units; then
  a heavy one. Does it snap shut?
- **Tripwire**, `NiptonHouse8Paranoid` (`0x00139522`): the same onto the wire, and an item
  thrown through it. Does the shotgun fire?
- **Pressure plate** (a reference whose base has script `0x00047A80`): the same.
- For one that goes off: disarm another of its kind and drop the item on it; and leave an
  item lying on an armed one that did not go off, go two cells away and come back.

Report for each trap, item and height whether it went off, with three tries each, and
whether an item that bounces off at once counts.
