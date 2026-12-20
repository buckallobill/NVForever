# How does a terminal show an image note?

Priority: P3
Needs: a save near a terminal with an image note (Fallout 3 content: the Overseer's terminal in Vault 101, Tale of Two Wastelands, "2241-02-10 Exhibit A" and "Exhibit B" under the scouting reports); screenshots.
Spec: #6147; docs/spec-notes/hacking.md §6; `engine/nvf-play/src/terminal/screen.rs` (`note_picture`, `picture_rect`, `welcome_hidden`)

NVForever now: an image note chosen on a terminal shows its picture (the note's XNAM texture) in the room under the welcome text and above the result line, as large as fits with its shape kept, centred across the screen, tinted the screen's green; with the terminal's "Hide Welcome Text when displaying Image" flag the welcome text and its separator are left off and the picture starts under the header [design]. Before, the screen showed only the note's name [observed: player report R-FTUUJNGQ].

In the original:

1. How large is the picture on the screen, and where: centred, left-aligned under the menu, or filling the screen?
2. Is it tinted the screen's green (or the Alternate Colors amber), or shown in its own colours?
3. Does the Overseer's terminal show its welcome text above the picture, or only the header?
4. Does the result line (the `>` prompt) stay at the bottom while the picture is shown?

Report for each: a screenshot of the terminal showing the picture.
