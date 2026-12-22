# Guest container edits and replies

[documented] At a387cb135d the menu moves the item before the guest samples the
container (engine/nvf-play/src/menu/model.rs, transfer_at, and
engine/nvforever/src/coop/loot.rs, guest_tick and apply_fixes). A reply can
replace both the edited count and the count used to find the next move.

[documented] The stream is ordered (engine/nvf-coop/src/rel.rs). Shared::open
sends stock ending in last, or Shared::refuse_open sends Refused. Shared::request
and Shared::refuse answer each valid request with its moves in order
(engine/nvf-coop/src/loot.rs). An empty net change can still mean two answers
are due. A refused take costs the guest the units it took (docs/design/coop-social.md,
Shared loot).

[hypothesis] Sample tracked menus before applying replies, including the final
edit on close. Undo edits to a refused menu immediately. Keep enough items in
the guest's pockets to repay unanswered takes before sending a put. Keep the
requests in order across visits. Only this visit's requests affect its stock.
Earlier answers still correct the player's inventory. A fresh open starts
with a fresh stock assembly, even if the last one was incomplete.
