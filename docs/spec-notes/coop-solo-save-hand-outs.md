# Co-op: what a guest's own save keeps of the host's quest hand-outs

NVForever's own design: the original has one player [design]. Companion to
`docs/design/coop-shared-progress.md` §2 and §4.1.

1. **Rule** [design]. Only quests acquired and progressed together
   reach a guest's own (solo) save, and only when their prerequisites hold there. An item,
   note or Caravan card a host quest's script handed the guest is such progress only when the
   character claimed the stage that handed it out.
2. **What is recorded** [design]. Every hand-out a guest takes (`Game::take_coop_gift_as`) is
   written to `CoopStory::hand_outs` with its quest and the stage of the host's quest then
   (`Gift::quest`, `Gift::stage`). The guest has it at once, as before.
3. **When it goes** [design]. At the guest's save (`Game::coop_story_to_undo`, used by
   `nvf_play::save`): a hand-out whose (quest, stage) is in the character's claim ledger
   (waiting or replayed) stays; any other is taken off the saved character: items as the story's
   other items are (up to what is still carried), the note off the notes, the cards off the
   Caravan collection. A hand-out that names a quest but no stage stays on any claimed stage of
   that quest; one that names no quest stays.
4. **Not covered** [design]. Caps and XP of a quest (the character's: "You still get XP and
   caps"), normal loot, purchases and what the guest was paid. A unique reward's live gate is
   unchanged: any claimed stage of its quest (`Game::coop_unique_allowed`); only what is kept in
   the own save is decided by the stage, because the offers and the hand-outs may reach a guest
   in either order.
5. **Not claimed means taken back, even if used.** What the guest used up in the session
   (rounds fired) is not given back; of the rest, up to the handed count is taken [design].
   A weapon carries a mark for this visit from the time the story gives it. Fitting a mod,
   wear and equipping keep the mark. Only matching units can pay for that gift, even if a
   different weapon looks identical. When the two are identical, spend the gift first.
   A spent gift costs nothing more. Ordinary gear has mark zero, local script gifts
   use `u32::MAX` and hand-outs are numbered from one. A later claim can keep just
   that stage's weapons. A saved checkpoint and the pack count together around
   a script call, including the guest's own gear. Moving between them gives or
   takes nothing, even if only one call counts. If a counted script takes an
   earned weapon, the save restores at most the number given under that mark
   less the copies in both places. Taking it back by hand counts too, even
   after a refit. A sale alone records no loss. Take-back of unearned gifts
   still reaches only the pack [design].
   A scripted drop that resets the weapon's condition keeps its mark. A host update
   of the guest's own drop keeps that local mark, including for a late pickup refusal.
   Marks stay out of files and network messages. Other items still use the closest
   match (#9521) [design].
6. **The guest is told** which items a save left out, once per item and visit
   (coop-shared-progress.md §4.1) [design].
