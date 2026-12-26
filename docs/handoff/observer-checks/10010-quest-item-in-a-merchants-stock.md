# Does barter list a quest item that is in the merchant's stock?

Priority: P2
Needs: any save that can `coc`; a person at the keyboard, or screenshots of the barter menu.
Spec: #10010; docs/spec-notes/barter-menu.md §4 (Quest items)

`VNovacSouvenirKeyMisc` 0x00090B7F is a MISC with the Quest Item flag that a result script adds to Cliff Briscoe's merchant container (`VendorContainerCliffBriscoeREF` 0x00172678) [observed: the records].

NVForever now: the merchant's side of the barter menu lists it with his other goods; the player's side never lists a quest item [hypothesis]. Until #10010 neither side did.

In the original, in Cliff's shop in Novac:

1. In the console, add 0x00090B7F to 0x00172678, then open his barter menu. Is it listed? Under which category, and at what price?
2. Buy it. With the menu still open, does it stay in the player's list? Is the storeroom key in the inventory after the menu closes?
3. Add any key (a KEYM record) to the same container and open barter again. Is the key listed?
4. Carry a quest item (MISC) and open barter. Is it missing from the player's list, or listed and refused?

Report each answer, with a screenshot of the menu.
