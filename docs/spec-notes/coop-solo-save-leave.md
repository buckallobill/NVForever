# Co-op: a guest keeps its experience when it leaves

NVForever's own design: the original has one player [design]. Companion to
`docs/design/coop-shared-progress.md` §5 and `docs/design/coop-save.md` §5.

1. **Rule** [design]. What the character earned beside the host (kill, quest and script XP,
   level-ups, the perks chosen, skill points, items it looted) is in the save the guest gets
   back, whichever way it leaves: the lobby screen's Leave, the main menu, the host ending the
   lobby or quitting, a lost connection past the grace time, a kick. Nothing restores the XP
   and level it had when it joined (`GameSnapshot::with_character_of` takes them from the
   game as it is now).
2. **Leave from the lobby screen** [design]. It used to drop the link and leave the guest in a
   copy of the host's world, where a later main menu or quit saved nothing. It now autosaves
   the guest's own game with its character, then loads that save (as the host-ended path
   does before the main menu). If no autosave was made in time it stays as before and the log
   says so.
3. **The autosave is not held up** [design]. A leaving guest's autosave ignores an open Pip-Boy or
   other menu, a conversation, a script's message box and a script that turned saving off
   (`nvf_play::save::LeaveSave`). Loading, death and a seamless door crossing still block
   saving. Each loading frame restarts the ten-second wait. On the first update at or after
   two minutes from the start of leaving, the guest stops waiting even under a loading screen.
   This drops a blocked request. A write already started can still delay handoff or exit [design].
   Only a successful write of this leave's snapshot counts. An older save can finish while the
   guest waits, even in the same slot. A later leave gets its own confirmation [design].
   [design] Process pickups before requesting this snapshot. While the host can
   still answer, wait within the same deadline. A grant adds the held units and
   a refusal discards them. If the lobby ends or the guest is kicked, apply any
   answers already received, then return unanswered units as on disconnect.
4. **Quit and load another save** [design]. A guest in the host's world that quits the game, or
   loads another save, autosaves its own game first by the same path (the quit and the load are held
   back until the autosave is written or the wait ends, `LeaveSave` applies), then quits or loads that
   save. A host's quit, single player, and a guest with no game of its own kept go as before. A
   guest that crashes has the save of the last time its game saved (the host's saves reach guests,
   `nvf_coop::progress::SaveForward`).
   Handle the menu and quickload requests before taking snapshots or handing over. A load
   keeps its chosen path. If the lobby ends during that wait, keep the same request and
   deadline and go to the main menu instead [design].
5. **Private loot on a return** [design, proposed, #6098]. The guest keeps an optional
   `engine.extra.guest_loot` map of visits by host in its own save. Each visit lists loose
   references and, per container, the host day, ceilings on taken forms and the remainder
   of a fresh roll if needed. A null ceiling protects gear flagged only during the visit.
   Apply this once after keeping the solo game and hearing that sharing is off. An absent
   record clears the previous character's history. See `docs/design/coop-save.md` §5.
