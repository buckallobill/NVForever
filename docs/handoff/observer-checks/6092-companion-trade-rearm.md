# When does a companion put on armour again after his trade screen?

Priority: P2
Needs: a save with Boone hired (any), a person at the keyboard or the companion trade screen driven by a script; screenshots of Boone before and after.
Spec: #6092; docs/spec-notes/script-functions.md (AddItem's equipment review)

NVForever now: when the container menu on a living actor closes and items moved between the lists, he reviews his inventory as AddItem makes him and wears the best armour and weapon he carries (`fnv_game::functions::items::review_after_trade`) [hypothesis]. The owner's report: Boone, his Merc Grunt Outfit taken, stayed unarmoured with armour in his pack until a cell change (Silver Rush) [observed: owner's playtest].

In the original:

1. Give Boone a second body armour (Leather Armor) in his trade screen, close it. Does he change into it at once, at the next cell change, or never?
2. Take his Merc Grunt Outfit, leaving the Leather Armor in his pack, close it. Does he put the Leather Armor on at once, at the next cell change, or not at all?
3. Take everything, then store only his 1st Recon Beret back. Does he wear it at once?

Report for each: what he wears right after the screen closes, after waiting 10 seconds, and after going through a door.
