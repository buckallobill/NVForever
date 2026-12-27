# What does Esc do in the container and barter menus?

Priority: P3
Needs: any save near a container and a merchant (Goodsprings: a refrigerator in a house,
Chet in the general store), the PC version with keyboard and mouse, and a controller for
item 4; no screenshots.
Spec: #8995; docs/spec-notes/barter-menu.md §5 ("Esc over the menus").

What NVForever does now (`engine/nvf-play/src/menu.rs` `esc_pauses`, `menu_keys` and
`quantity_keys`, `engine/nvf-play/src/pause.rs` `OverMenu`), an owner request [design,
#8995]:

- Esc in the container or barter menu opens the pause menu over it; the menu stays open
  under it. Continue goes back to the menu with the same list focused, the same rows
  selected and scrolled, and any "How many?" prompt still open with its amount.
- E (container) and X (barter) close the menus, as do Tab and a controller's B. E (and B)
  cancel "How many?".
- A barter over a conversation: the pause menu opens over both, Continue goes back to the
  barter with the conversation under it.

In the original, open a container with several items, move to its list and select a row
other than the first, then:

1. Press Esc. Does the container menu close, or does the pause menu open? If the pause
   menu opens, is the container menu still drawn under it?
2. If the pause menu opened: choose Resume (or press Esc again). Is the container menu
   back with the same row selected, or is it closed?
3. The same in Chet's barter menu, with one item put up for the trade: does the item stay
   put up after Resume? Then with "How many?" open (put up part of a stack): does Esc
   cancel the prompt, close the menu, or pause?
4. With a controller: in each menu press Start, then (in the menu again) press B. What
   does each do?

Report what happens at each step. If the original differs, the difference goes to
docs/owner-review.md (the behaviour stays the owner's choice).
