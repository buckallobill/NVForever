# Player-made launcher themes

Status: phase 1 (custom colours, the editor, the way back, the update popup) is built in #6950, on top
of the built-in themes (#6752); phase 2 (the background picture) is built in #7078; phase 3 (button
pictures, the window icon) is built in #7134; phase 4 (launcher styles) is built for #6949. The maintainer answered #6949's questions on 2026-12-09. Everything here is [design]: no value or
behaviour is read from the games. The built-in themes are `docs/design/launcher-themes.md`. Code:
`src/theme.rs` (the palette at run time), `src/readable.rs` (the readability table, Simple mode),
`src/custom_theme.rs` (files, names, theme.json), `src/app/themes.rs` (the dropdown, editor, popup).
The player page is `docs/launcher-themes.md`.

## Why

Players asked for a launcher they can make their own: their colours (a hot pink launcher if they
want one), a picture behind it and on its buttons, their own window icon. NVForever's built-in
themes (Classic, Mojave amber, Phosphor green) stay exactly as they are, and getting back to one is
always one click.

## Goals

- **Customise…** in the theme dropdown copies the theme in use into a new custom theme the player
  names, and opens an editor.
- **Simple** mode: two pickers, **Background** and **Accent**; everything else is worked out to stay
  readable. **Advanced** mode: every colour, the look switches and the pictures.
- **Show** previews edits across the launcher; **Save & Apply** keeps them.
- A revert that always works, even when a custom theme is unreadable.
- Any number of custom themes, kept across launcher updates.

## Non-goals

- Changing the built-in themes. A custom theme is a copy; the built-ins are never edited.
- The Android launcher (stays Classic); the game's in-game UI colour. Fonts and animated pictures are not
  part of phases 1-4; Phase 5 and Phase 6 (sections after Phase 4 below) are decided (#6949).
- Sharing themes (zip import or export, a gallery). Copying a theme folder by hand may be documented
  later, after this is merged.
- Steam Deck Game Mode (no file manager or drag-and-drop there; Desktop Mode works).

## Anti-goals

- Shipping pictures for themes. The only looks with pictures NVForever ships are the styles of phase 4
  (maintainer decision, 2026-12-25, #6949; `CREDITS` in each style's folder); pictures players add are their own files, and the docs say
  not to use or share game art (LEGAL.md).
- An unreadable launcher by default: Simple mode can't make one, and the way back always stays readable.
- Writing anywhere but the launcher's home (`EngineHome`, the folder of `NVForever.ini`).

## Phases

Each phase is its own issue and pull request.

1. Custom colours, the editor, revert and the update popup.
2. A background picture behind the whole window.
3. Pictures on buttons and the window icon (after #6646, which touches the same buttons).
4. Launcher styles (`[design]`, #6949): built-in looks of pictures for the bars, the page, cards, text boxes,
   buttons, page icons, headings and warnings. They stand beside the themes: a theme is colours, a style is a
   look, and each is picked on its own.

## Design

### Where themes live

- `<home>/themes/<folder>/theme.json` (+ its pictures from phase 2). `<home>` is the launcher's home.
- `NVForever.ini` `[Launcher] Theme=custom:<folder>`; the built-in ids stay `classic`, `mojave`,
  `phosphor`.
- The player names the theme. The folder is that name with characters a folder can't hold replaced by
  `-`. Refused, with a message: `; # = [ ]`, a leading `.`, a built-in theme's name (ignoring case),
  Windows reserved names (`CON`, `NUL`, `COM1`…), names over 40 characters, and a folder name already
  taken (compared after replacement, ignoring case). The Windows rules apply on every system.
- The shown name is theme.json's `name` when it maps to the folder name; otherwise (a folder renamed by
  hand) the folder name is the id and the shown name, and is written back on the next save. Two folders
  that collide ignoring case: the later in case-folded order is skipped with a message.
- At start only the theme.json files are read (each capped at 64 KB before parsing). The folder is
  rescanned the same way when the dropdown opens. Folders starting with `.` are skipped.
- Nothing is written before the first Save & Apply. Saving goes through `<home>/themes/.staging-<random>`
  (removed at start if left over) and a rename; re-saving an existing theme writes file by file,
  theme.json last. Deleting moves the folder to the system trash (`trash`), after a confirm; where the
  trash fails, a second confirm offers a permanent delete.
- The `themes` folder lives in the home beside `saves\` (listed in `install-layout.md`). Nothing
  NVForever ships deletes the home on desktop (the release is a folder; there is no uninstaller); on
  Android, uninstalling the app deletes the home, saves and themes alike (`android.md`).

### theme.json

```json
{
  "version": 1,
  "name": "Hot Pink",
  "author": "",
  "based_on": "classic",
  "mode": "simple",
  "simple": { "background": "#FF69B4", "accent": "#7A1FA2" },
  "hand_picked": ["text"],
  "palette": { "gold": "#7A1FA2", "bg": "#FF69B4", "...": "every Palette field, #RRGGBB" },
  "look": { "corner": 4, "upper_headings": false, "glow": false, "scanlines": false },
  "picture": { "file": "background.png", "fit": "cover", "position_x": "centre", "position_y": "middle", "panels": "even", "panel_opacity": 40, "box_opacity": 60, "button_opacity": 70, "copied": true },
  "passed": true
}
```

- Colours are `#RRGGBB` (eframe has no `serde` feature, so `Color32` is written by hand). `corner` is
  clamped to 0-16. `author` is optional, one line, up to 60 characters.
- Fields the launcher doesn't know are kept when it saves the file again.
- `passed` records whether the theme passed the readability table when it was saved (the update popup
  compares against it).
- `picture` (phase 2): `file` is a bare name in the theme's folder (no separators, `..`, `:`, device
  names, trailing dot or space; extension png, jpg, jpeg or webp); `fit` is `cover`, `contain` or
  `stretch` (an unknown value is drawn as Cover and kept until the player picks one); `panels` is `even` or
  `items` (missing in a theme from before the choice, or unknown: `items`); `position_x` is
  `left`, `centre` or `right` and `position_y` is `top`, `middle` or `bottom`: the part Cover keeps
  (missing or unknown: the middle, and an unknown value is kept); `panel_opacity` is the percent the
  panels are drawn at, 0 to 100 (missing or not a whole number: 85, as before the default was 40);
  `box_opacity` and `button_opacity` are the same for the boxes in the pages and for the buttons (missing
  or not a whole number: solid, as before there was a choice);
  `copied` marks a file the launcher
  copied in under its own name (`background.<ext>`, `background-<n>.<ext>`), the only kind it ever
  replaces or deletes. Unknown keys are kept.
- `version` is the launcher's theme-format number. An older file gets the colour slots it lacks from its
  built-in theme, in memory only; the file is rewritten on the player's next Save & Apply.

### The palette at run time

- The palette in use lives in a `thread_local!` `Cell<Palette>`; `theme::p()` returns a copy (`Palette`
  is `Copy`, so `theme::p().gold` call sites stay as they are).
- The App owns a theme registry (built-ins and custom themes, by id, case-insensitive). It resolves the
  INI's id at start, in `reload_ini` and on Save, then calls `theme::set_palette`. An id it can't resolve
  gives Classic and a lasting note in the dropdown tooltip; the INI is left as it is.
- **Show** is a preview layer above the saved palette that `reload_ini` never clears. It ends when the
  player turns it off, saves, or closes the editor.
- `theme_applied` becomes a revision number, so re-saving the theme in use applies it again.
- New palette fields: `accent_text` (accent-coloured text and links; equal to `gold` in the built-ins)
  and `on_bad` (text on red fills such as "Delete them", `app.rs:3275`; equal to `on_gold` in the
  built-ins). The 26 text uses of `gold` in `app.rs` (`.color(theme::p().gold)`) and egui's
  hyperlink colour (`theme.rs:372`) read `accent_text`. The built-ins
  look exactly as before.
- The frame (#6752's `own_frame`): every palette but Classic's draws egui's window and menu frame,
  hover and press fills and open widget in its own colours and corners (window and menu radius 0 when
  square, else the corner but at least 6). A custom theme whose colours or look differ from Classic gets
  it; an unedited copy of Classic looks exactly like Classic.
- `apply()` (through `style_for`) also sets egui's own widget colours from a custom theme's palette
  (widget text and marks, combo arrows, slider and scrollbar handles, the text cursor). The built-in
  themes keep egui's dark marks, so they draw pixel for pixel as #6752 does (compared by screenshot on
  the Settings and Game folder pages). A test lists every `Visuals` colour it sets. A theme with dark
  text uses egui's light base; one with light text the dark base. Glyph gamma stays 0.75: the light
  screenshots show no defect.

### Readability

All ratios are WCAG contrast ratios. One table, used by the tests, the editor's warnings, the
Save & Apply confirm and the update popup:

| Pair | Floor |
|---|---|
| `text`, `weak` on `bg`, `panel`, `card`, `button`, `button_hover`, `button_active`, `selected` | 4.5:1 |
| `text` on `selection` | 4.5:1 |
| `accent_text` on `bg`, `panel`, `card`, `button`, `selected` | 4.5:1 |
| `gold_text` on `bg`, `panel`, `card` | 4.5:1 |
| `on_gold` on `gold`, `gold_hover`; `on_bad` on `bad` | 4.5:1 |
| the big buttons' second line on their fill: drawn at 80% (`gamma_multiply(0.8)`) where that keeps 4.5:1, else at full strength (`readable::sub_line`; the built-ins keep 80%); always at full strength over a button picture, because the plate is made for that | 4.5:1 |
| `bad`, `good`, `loser`, `separator` on `bg`, `panel`, `card` | 4.5:1 |
| text on the button-picture plate (phase 3) | 4.5:1 |
| `gold_dim` on `bg`, `panel`, `card`; egui's check and radio marks on button states | 3:1 (warning only) |
| `gold` (as a fill or stroke) on `bg`, `panel` | 3:1 (warning only) |
| `good`, `bad`, `gold` apart from each other | OKLab distance 0.10 or more |

- `line` has no floor, as on main. None of the built-ins reaches 3:1 on `bg` and `panel` (Classic
  1.35-1.45:1, Mojave amber 1.72-1.81:1, Phosphor green 1.88-1.97:1). Panel and window borders are
  decorative, but `line` is also the resting edge of controls (`widgets.inactive.bg_stroke`: an unchecked
  checkbox, a text box), where 3:1 is the usual floor for a control's edge. This work keeps the built-ins'
  look; raising `line` is left to the maintainer as a follow-up (#6949).
- `winner` equals `good` (as in every built-in).
- A theme **fails the table** when a 4.5:1 pair fails. Only that triggers the "Save anyway?" confirm,
  the dropdown's switch to the base colours and the update popup; 3:1 pairs and the distance show a
  warning in the editor.
- Named exceptions for the built-ins record the exact pair and colours: Classic `weak` on
  `button_active` (`#9AA3B2` on `#333B4D`, 4.41:1; dim text on a button only while it is held down, kept
  so Classic stays main's look). A custom theme keeps an exception while both colours of
  that pair are unchanged. (Checked against `theme.rs`'s values: Mojave amber and Phosphor green pass every
  4.5:1 pair; the smallest OKLab distance in any built-in is Mojave's `good`-`gold`, 0.125.)
- Scanlines: the darkened pairs are checked the same way (as `scanlines_keep_text_readable` does for the
  built-ins) when a custom theme offers scanlines.

### Simple mode's colours

Inputs: Background `B` and Accent `A`, and the base built-in theme the custom theme was made from. The
derivation is relative to that base: unchanged inputs give the base palette exactly (a property test).

1. **Text side.** Light text on a dark `B`, dark text on a light `B`: the side where white or black has the
   higher contrast on `B`. `text` and `weak` keep the base's lightness gap from that end, adjusted until
   both reach 4.5:1 on every surface in the table.
2. **Surfaces.** For `panel`, `card`, `button`, `button_hover`, `button_active` and `selected`, the base's
   OKLab lightness difference from its `bg` is applied to `B`, toward the text side (lighter on a dark
   theme, darker on a light one), with the base's hue offset kept. If the steps don't keep `text` and `weak`
   at 4.5:1 on `button_active`, they shrink.
3. **Accent.** `gold = A` exactly, never moved. `gold_hover` keeps the base's offset from `gold`.
   `accent_text` is `A` if it passes its row of the table, else `A` moved in lightness toward the text side
   until it does. `gold_text` the same, from the base's offset. `gold_dim` toward 3:1. `on_gold` and `on_bad`:
   the base's colour if it passes, else black or white, whichever reads better on every fill they are drawn
   on.
4. **Tints.** `button_hover`, `selected` and `selection` carry the base's accent tint, scaled down until
   the table holds.
5. **Status colours.** `bad`, `good` (= `winner`), `loser` and `separator` keep the base's hue and move in
   lightness until they reach 4.5:1 on their surfaces, then in hue until `good`, `bad` and `gold` are 0.10
   apart in OKLab.
6. **Nudge.** Only if `text` can't reach 7:1 on `B`, or the surface steps run out of the 0-1 lightness
   range, `B` itself moves in lightness, away from the text side, by the smallest amount that fixes it. The
   picker keeps the player's value; the editor shows the value used, with "adjusted for readability".

Colours the player picked by hand (`hand_picked`) are never derived again; a per-colour **Reset** clears the mark.
The look switches (corner, capital headings, glow, scanlines) are untouched by Simple mode.

### The editor

- An egui window inside the launcher, opened by **Customise…** (a new theme, made from the theme in use;
  from a custom theme it keeps the same built-in as base) or **Edit <name>…** (shown while a custom theme is
  in use). The suggested name is "<Built-in> custom", then "… 2".
- While it is open, the dropdown's theme entries, Customise…, Edit… and Reset are greyed (Scanlines stays
  live), and every file dropped on the launcher goes to the editor, never to the mod installer. In phase 1
  a dropped picture gets "Pictures come in a later version", anything else "Close the theme editor to
  install mods."
- Simple / Advanced switch. Going from Advanced to Simple keeps everything: hand-picked colours stay.
  In Simple, a line names hand-picked colours that have become hard to read.
- Advanced shows each colour with an opaque picker, a hex box, a Reset, and a warning where its pairs fail.
- **Show** (a toggle), **Save & Apply**, **Revert to <built-in>** (puts back the built-in's colours and
  look switches, clears the hand-picked marks, keeps pictures, unsaved until Save & Apply), **Delete**, **Open this theme's folder** (for an unsaved theme: "Save the theme to make its folder?").
- **Name** and **Author** boxes at the top; a changed Name renames the theme on Save & Apply.
- Save & Apply: rename the folder if the name changed, write the theme, then the INI key (no reload). If the INI write fails, the folder gets its old name back. A theme that
  fails the table asks "Text is hard to read. Save anyway?".
- Closing without saving goes back to the last saved look.
- A standing line: "Launcher updates can change how custom themes look."
- The editor draws in the base built-in's colours: a guard (`theme::scoped`) puts that palette in a layer
  of its own above the others and swaps egui's global style around its `show` call, and restores them,
  also on a panic; a theme switched inside it stays switched. The dropdown and its Reset use the colours
  on screen, and the base's whenever those fail the table (a saved theme or the Show preview).
- Opening the dropdown reads the themes folder again and applies the theme in use from it, so a
  theme.json edited by hand shows without a restart. Test: a theme with 1:1 text still
  draws the editor and the way back readably.

### Revert

- A small **Reset** button beside the theme dropdown while a custom theme is in use: "Back to <built-in>".
  (A word, not an arrow: the launcher's fonts have no arrow glyph on every system.) It switches the
  launcher and writes the INI, like picking the built-in in the dropdown.
- In the editor: Revert to <built-in>, and a Reset per colour.
- Deleting the theme in use switches to its built-in and writes the INI first, then frees its pictures
  and closes the editor.
- By hand: `Theme=classic` in `NVForever.ini` (on the player page).

### Launcher updates

When the theme in use (at start or on switching to it) had colour slots filled from its built-in theme,
or fails the table where it passed when last saved, a popup says: "This launcher update changed how
custom themes are drawn. <Theme> may not look right." Buttons: **Switch to <built-in>** (keeps the custom
theme), **Open the editor** (switches, then opens it), **Keep it**. It shows once per theme per format
number, recorded in `NVForever.ini` (`[Launcher] ThemeUpdateSeen=<folder>@<format>|…`), so dismissing it never rewrites the theme file.

### Pictures (phases 2 and 3)

- PNG, JPEG or WebP, checked by their first bytes; the first frame only. Up to 20 MB per file (bigger is
  refused). Long side up to 3840 px for the background, 1024 px for button pictures, 256 px for the icon;
  bigger ones are scaled down. Dimensions are read from the header and capped before decoding; decoding
  runs on a worker thread with `image` limits, every time a picture loads (the folder is the player's to
  change); EXIF orientation is applied. Own texture handles, not egui's URI loader.
- Unsaved pictures are held in memory for Show and written on Save & Apply. Pictures are decoded for the
  theme in use and the one being edited, and freed otherwise.
- Adding a picture: **Choose…** on its slot (the file dialog the game folder page opens), a typed path,
  drag-and-drop where it works, or Open this theme's folder and pick from the pictures found there.
- **Background** (built, #7078): the whole window behind every panel; Cover, Contain or Stretch.
  Cover keeps the part **Position** names (left, centre, right; top, middle, bottom; the middle by default).
  - **Panels** in the editor says how they lie over the picture. **Even** (the default for a new picture): the
    page and each bar are one panel of their own colour at the backings' alpha, so the picture shows evenly.
    **Behind items** is what follows; themes saved before there was a choice keep it.
  - While a picture is drawn, the window's background and the top, side and bottom bars have clear
    fills, and each puts a backing of its own colour behind every shape it draws (`theme::backed`):
    shapes grown by 4 px that then touch share one backing. The picture shows untouched elsewhere: the
    gaps between cards, the sidebar's empty space, round the bars' text, below a short page. Cards,
    buttons and text boxes are as solid as their own sliders say (below). A first version drew the whole window at the floor;
    over a busy picture that was 88-97 % opaque and the picture barely showed (user's call, 2026-12-09).
  - The backings are drawn at the opacity the player asked for, 0 to 100 %, 40 % for a new picture
    (user's call, 2026-12-24; before, the launcher raised it to the floor, and a bright picture barely
    showed). Saved themes get what they asked for too. Nothing hides the picture for readability.
  - **Boxes and buttons** (user's call, 2026-12-24). **Box opacity** (60 % for a new picture) is the alpha of
    the cards and list rows (`theme::box_fill`), **Button opacity** (70 %) that of tabs, buttons, dropdowns
    and text boxes (`theme::button_fill`; `theme::backed` gives it to egui's own widgets). Only what is
    drawn in a panel gets them: windows, menus, opened lists and the theme editor lie over other words
    and stay solid, as do gold and red buttons, button pictures, check boxes and sliders. A selected
    button gets a gold line, for its ground may be thin. egui dims all of a switched-off widget; the
    ground is given back (`theme::undim`), so that only its words and line are dimmer. With a style worn
    nothing changes, for the picture rests.
  - **Outline.** While a picture is drawn, every text that `theme::backed` puts straight on a panel gets
    a soft outline in the panel's colour under it (`theme::outline`): the same letters eight times one
    pixel out and eight times two pixels out, the outer ones at half strength. Letters too near
    to that colour (the dark ones on the open, gold Settings tab) get a gold one. Text on an opaque
    ground of its own (a card, a button, a button picture) gets none, and nothing is drawn without a picture.
    Measured as the difference between one page over a white and over a black picture at 0 %, it hides
    94 to 100 % of the picture in the pixels touching the letters (`readable::OUTLINE_ALPHA`).
  - The floor only decides the warning "Text may be hard to read over this picture. A higher opacity
    helps." (`readable::weak_over`): shown when panel and outline together hide less than the floor
    asks, or the colours do not read even on solid panels. The floor is the least alpha at which
    every 4.5:1 pair of the table that sits on `bg` or `panel` (and their scanlined forms) still passes
    over the darkest and the brightest colour the picture can show: the decoder records each
    premultiplied channel's least and greatest value and alpha's (`theme_picture::Range`), and
    `Range::over` composites them over the opaque `bg` (Contain adds `bg` for its bars). Linear sampling
    and mipmaps only average pixels, and the blend and luminance rise with each channel, so every
    colour drawn lies between the two, as black and white bound any picture. The floor is never above
    the palette's own over black and white (classic 95 %, mojave 97 %, phosphor 88 %); measured on
    generated pictures: a dark gradient 82 / 89 / 61 %, a mid-grey plasma 94 / 96 / 86 %.
  - The table and `passed` never include the picture.
  - Loading: a coordinator thread, a reader per file (10 s without progress fails it), one decode worker
    in `catch_unwind` with a 60 s watchdog, at most four stuck threads. Before decoding, a
    `picture-loading` marker in `<home>` (pid, path, length, modified time) is written; a marker left by
    a dead launcher makes that file skipped once ("The last picture did not load, so it was not tried
    again."). Pictures are premultiplied once at decode (no fringe at see-through edges).
  - Memory: a picture whose estimated decode (output, file copy, progressive JPEG coefficients, the
    shrunk picture twice over as RGBA) is over 512 MB is refused before decoding. Measured with a
    counting allocator on 8000 x 8000 pictures (the ignored test `decode_peaks_against_the_estimate`):
    peaks of 225 MiB (PNG, baseline JPEG), 286 MiB (lossy WebP) and 427 MiB (lossless WebP), each
    under its estimate (0.47-0.89x); a 16-bit PNG, a progressive and a CMYK JPEG of that size are
    refused. Before the shrink buffers were counted the estimate fell short by up to 1.22x.
- **Buttons** (built, #7134): every button is made through `theme::button` / `theme::selectable`
  (#7210, `clippy.toml` refuses `egui::Button`; the other parts of a page: launcher.md, "Adding to the
  launcher"), with a `theme::Kind`: `Play` (the big Play button),
  `Regular` (Open folder, Cancel, Apply, the smaller big buttons) and `Tab` (the sidebar and the
  Settings tabs) can wear a picture; `Own` (the red danger buttons, the gold Save-style buttons) keeps
  its colours. `big_button`, which paints itself, goes through `theme::paint_look` with `Play` (primary)
  or `Regular`. Dropdowns, menus and dialogs are never dressed: a picture is drawn only
  for a button on the launcher's own pages (not in a window, a dialog or a menu) and never in the theme
  editor, which draws in its base theme's palette.
  - theme.json: `buttons` holds `play`, `regular` and `tab`, each `{ "file", "hover_file", "pressed_file",
    "copied", "hover_copied", "pressed_copied" }`; every key is optional except `file`, and a hover or
    pressed picture counts only beside a `file`. `copied` marks a file the launcher copied in under its
    own name (`button-<kind>.<ext>`, `button-<kind>-hover.<ext>`, `button-<kind>-pressed.<ext>`, then
    `-<n>` if the name is taken), the only kind it replaces or deletes. Unknown keys and kinds, and values
    that are not what they should be, are kept as they are. A button picture is stretched to the button.
  - Drawing, in order: the picture; the hover picture when hovered and the pressed picture when pressed
    (or, for a tab, on), else the picture with a tint (white at 40/255 for hover, black at 72/255 for
    pressed); then a plate; then the label. The plate is the button's theme colour (gold for Play, `button`
    for the others, the fill the caller gave a tab) behind the whole button less 3 px, and only as opaque
    as it needs to be: the least alpha at which the label keeps 4.5:1 (the table's "text on the
    button-picture plate" row) over the darkest and the brightest colour the picture can show, tint
    included, and on the plate's side of the label's brightness. If the picture is already easy to read on
    there is no plate. The same bounds as phase 2's floor (`theme_picture::Range`), worked out
    over `bg`, `panel` and `card`, since a button also stands on a card. From one state to the next the
    pictures and the tints fade over each other in a moment (launcher.md, "Under the mouse").
  - A theme with no button pictures draws exactly as before (a test compares the shapes with egui's own
    button).
- **Window icon** (built, #7134): theme.json's `icon` is `{ "file", "copied" }` (file `icon.<ext>`,
  `icon-<n>.<ext>`). The window opens with NVForever's icon and `main.rs` reads no picture file, so one
  that hangs or breaks the decoder cannot keep the launcher from opening. The theme's icon takes its
  place once the loader has it: a moment after the start, or when the theme in use changes or is saved. A
  theme without an icon, or with one that does not load, puts NVForever's icon back. The window gets the
  icon through an egui viewport command, which on Windows changes the title bar's icon only; there the
  launcher sets the title bar's and the taskbar's through winit, in a frame where the window has the
  focus (eframe sets the icon the window opened with in the first such frame
  [documented: eframe 0.37, `src/native/app_icon.rs`]). A picture that is not square is centred in one. The editor shows the icon as a
  thumbnail and says that some Linux desktops (Wayland ones) do not let a program set its window icon. The
  NVForever logo in the top bar is not swappable.
- **The editor** has a "Button pictures and window icon" section in Advanced mode, under the background
  picture: a row for each of the nine button pictures and the icon, each with a thumbnail, a path box
  with **Use** (Windows adds **Choose…**) and **Remove**. Removing a kind's own picture takes its hover and
  pressed ones with it. **Show** draws the draft's pictures across the launcher. A picture picked but
  not saved is held in memory and copied on **Save & Apply**; a picture that did not load blocks the save
  with its reason. **Customise** from a theme with these pictures copies them too.
- Loading: the same loader, caps and `picture-loading` marker as the background, one slot for each
  picture (`Slot::Part`) for the theme in use and for the draft, button pictures drawn from at most 1024
  px and the icon at most 256 px. A picture nobody wants any more (the theme was switched, the editor
  closed) is dropped and its texture freed.

### Phase 4: launcher styles

`[design]` (#6949). The launcher says "style"; the code says `skin`, since egui has a `Style` type.

- **What it is:** a look, worn over the theme in use. One theme and at most one style are on at
  the same time; picking one never changes the other's setting. Four are built in, *Riveted Metal*, *Atomic Radio*,
  *Desert Dusk* and *Roman Crimson*, drawn after four mockups by **Certified Unlucky**. Players cannot add styles: `theme.json`
  has no key for one. Without a style the launcher draws as before.
- **Setting:** `[Launcher] Style=<id>` (`riveted`, `atomic`, `dusk`, `roman`). Missing, empty or unknown means none, the
  default. The dropdown lists the styles with a tick box each; clicking the ticked one turns it off. The hover
  text names the author and the theme the style was made to match.
- **With a player-made theme:** its colours and window icon stay, its background and button pictures rest while
  a style is on. While the theme editor's **Show** is on, the style rests instead.
- **Files:** `crates/nvf-launcher/skins/<id>/` holds `skin.json`, WebP pictures and `CREDITS`; the list of
  styles and their pictures is `STYLES` in `src/skin.rs`, built into the program. They decode on a background
  thread. A style with anything wrong in it is refused whole and the launcher draws plain; the dropdown says so.
- **After a crash:** `style-loading` stands in the launcher's home while the pictures decode. If it is left over,
  the next start keeps that style off until it is picked again. A crash later, in drawing, is not covered.
- **`skin.json`:** `format` (`1`), `author`, `metrics`, and:
  - Parts: `top_bar`, `side_bar`, `bottom_bar`, `top_bar_centre`, `top_bar_readout` (the ground of the release
    countdown), `bottom_bar_strip`, `message_frame`, `page_scene` (a picture behind the whole page),
    `content_frame`, `content_decoration`, `card_frame`, `text_box_frame`, `selected_marker`, `title_ornament`,
    `heading_ornament`, `section_ornament`, `warning_plate`.
  - Buttons `main_button`, `button`, `page_button`, each with `normal` and, where the style has them, `hovered`,
    `pressed`, `disabled` and `selected`.
  - `icons.<key>`: `home`, `settings`, `mods`, `code_mods`, `game`, `coop`, `benchmark`, `website`, `github`,
    `introduction`; `selected` inside one is the icon of the open page.
  - A picture is `{ file, insets, text, edge, density, … }`; only `file` is needed. `insets` (`[left, top, right, bottom]`, pixels) say
    where it is cut in nine, `text` how far in the words stand on it, `face` how wide its rim is
    (on a button what a backing covers, on `content_frame` where the page's screen begins; without it `text`),
    `corner` how round the screen's corners are, `edge` whether the pieces between the
    corners are stretched (`"stretch"`, the default) or repeated (`"tile"`: the edges, `"repeat"`: the middle too).
    `density` is how many pixels make a point (`1`, the default, or `2`). `anchor` is the corner of
    `content_decoration`; `"around": true` lays an ornament round its words; `"clear": true` leaves the top bar's
    centre out where it would meet the pieces at the bar's ends; `"mark": true` keeps the launcher's triangle on
    the picture of `main_button`.
  - `light` inside a part is another whole part, worn while the theme's page is light.
  - `ink` is a style's own words (`text`, `weak`, `accent`, `good`, `bad`) and the backing's colour (`plate`);
    inside a button's picture it is `text` and `plate`. See "Readable" below.
  - `blend` says how the style goes with a theme, see "Theme and style" below: `paper` and `accent`, the colours a
    light theme leans to; `play`, how Play's face is told from its metal (`light`, the face's OKLab lightness, and
    `frame`, the metal's width in pixels; without it the face is what has a strong colour); `shade`, how far in
    from the left and the top the page's dark edges begin, in pixels; and `ink`, words for light themes only.
  - `"keep": true` on a part leaves its picture as it is in every theme.
- **Theme and style (`src/blend.rs`, `[design]`):** both go half of the way. While a style is worn, a light theme's
  surfaces lean to the style's paper and its accent to the style's; a dark theme leans, less far, to Mojave amber,
  and the style's pictures lean to the theme: lit lines and icons to its accent, metal a little to its ground.
  On a light page the frames get lighter and the page darkens towards its edge; the bars stay dark. Words are then
  moved towards black or white until they read. The theme's own file and setting are never changed, and without a
  style its colours are exactly its own. Mojave amber, which the styles were made for, stays as it is, pictures
  and all. Lamps and neon shine in their own colours in every theme: Atomic Radio's tubes (`top_bar_centre`) and
  Desert Dusk's bulbs and neon (`top_bar`, `top_bar_centre`, `bottom_bar_strip`) say `keep`.
- **Sizes (`metrics`, in points):** `top_bar_height`, `content_margin`, `card_margin`, `side_bar_margin`,
  `bottom_bar_height` (the default height: the player's own wins), `bottom_bar_padding`, `warning_padding` and
  `theme_box_end` (where the place for the theme dropdown ends in the top bar's picture, if it has one). In a
  small window the top bar shrinks down to 60, the page's margin to 8 and the bottom bar to 48, until the page
  keeps 500 x 300.
- **Drawing (`src/skin_geometry.rs`, `src/skin_paint.rs`, `src/button_look.rs`):** pieces meet on whole screen
  pixels. A bar of any width repeats its texture; scenery keeps its size at the sides and plain sky fills the
  middle. A test keeps the built-in pictures small: at most 3840 pixels a side for what belongs to a bar and for
  the scene, 1024 for frames and buttons, 256 for icons and ornaments, and 64 MiB of textures for a style in all.
- **Scanlines** are on the page's screen only, inside the style's `content_frame`, and follow its round corners:
  the bars and dialogs have none. Without a style they cross the whole window, as before.
- **Readable:** every word keeps 4.5:1 on the art, in a theme with scanlines also under strong ones. The launcher
  measures the darkest and brightest colours of a picture where its words stand and puts a backing behind them,
  only as solid as they need. Where the theme's words would need so much of it that the picture is hidden, the
  style's `ink` is used, if that needs less. The scene behind the page is only as strong as the page's words
  allow, and cards over it only as see-through. A theme whose own colours are unreadable is not rescued.
- **Not dressed:** dialogs, menus, tooltips, scroll bars, the red and gold buttons, the rows of the mod
  list and the load order, the theme editor. The launcher's logo stays its own.
- **The art is under `GPL-3.0-or-later`** (matching the project licence). `CREDITS` in each folder names Certified
  Unlucky, Nano Banana 3, how the pieces were cut/rebuilt, and the licence. The pictures are named one by one in `.github/workflows/game-data-guard.yml` (LEGAL.md,
  "Licence").

### Phase 5: custom fonts (decided)

All items are `[design]` (#6949, #9516, decided by the maintainer). Built-in styles (`skin.json` `"font"`,
referencing a file in `BuiltIn::fonts`) and player-made themes (`theme.json` `"font": { "file", "copied" }`)
may supply a heading font (TTF or OTF).

- **Isolation (`src/fonts.rs`):** custom heading fonts load into their own `SKIN_TITLE` family, and the
  Theme Editor's live preview uses `EDITOR_PREVIEW`. The existing `TITLE` family stays on the system font.
  `fonts::heading(ui, size)` uses `SKIN_TITLE` only on `Order::Background` when not `theme::is_scoped()`,
  replacing only the top-bar launcher title, page headings (`skin_paint::name` / `heading`), and sidebar tab
  labels. Body text, dialogs, menus, tooltips, the Theme Editor, Play buttons, news titles, and the Mods page
  heading stay on the system font.
- **Caching and transitions:** base `FontDefinitions` (system UI font + egui defaults) are cached once in a
  `OnceLock`. `HeadingFonts::sync` calls `ctx.set_fonts` only when the active font `Arc` pointer changes,
  never per frame. Precedence: Theme Editor **Show** preview > worn built-in style font > custom theme font.
- **Limits and safety:** at most **2 MiB** per font file and **200 MiB** total per custom theme folder
  (`save_with` checks `folder_bytes + incoming`). Off the UI thread (`skin::read` for built-in styles;
  `ThemeFonts` worker thread for custom themes), files are checked for symlinks (`symlink_metadata`), size,
  magic bytes (`\x00\x01\x00\x00` / `true` for TTF, `OTTO` for OTF), and a throwaway `epaint::Fonts` layout
  inside `catch_unwind` (no new Rust dependencies). Any missing, oversized, unreadable, or corrupt font is
  logged and falls back to `None` (system heading font), never crashing the launcher. Missing glyphs fall
  back to the system font glyph by glyph.
- **Theme Editor (`src/app/themes.rs`):** Advanced mode adds a **Heading font** section matching the
  background picture picker: **Choose…**, a typed full path (with `~`, quote and `file://` handling) +
  **Use**, drag-and-drop for `.ttf`/`.otf` files, an **In this theme's folder** list with **Refresh**, a
  live preview line, **Show** to preview across the launcher, **Save & Apply** (copies as
  `heading-font.ttf` or `.otf` with `copied: true`; replaced/removed launcher copies move to the bin via
  `files_to_bin`), and **Remove**. Simple mode shows a hint when a custom theme already carries a heading
  font.
- **Bundled fonts (follow-up):** none are bundled with the four built-in styles yet. Any font later bundled
  with a built-in style must be open-licensed (OFL or similar), sit beside its licence text, be registered in
  `tools/release/third_party_licenses.py` `NOTICES`, and credit its author in `CREDITS` and `LEGAL.md`.

### Phase 6: animation (6a agreed conditionally; 6b open)

All items are `[design]` (#6949, #9517). Styles up to Phase 5 remain static. Per the maintainer
decision (2026-12-30), implementation splits into two follow-up code phases:

- **Phase 6a — built-in style animations and governor (agreed conditionally, zero new
  dependencies):** `skin.json` small glows and lamps (`<= 2 Hz` at most), the master off-switch,
  OS reduced-motion handling, the two-stage weak-hardware governor, and measured idle cost at
  `1180×760`. Agreed only if cost is small: on by default only if measured cost is small, and
  off when Windows has animations turned off.
- **Phase 6b — player-made custom-theme animations (open — not decided, no code yet):** animated
  WebP, APNG, and GIF on background and buttons (adds `image`'s `"gif"` feature), per-slot caps,
  worst-case `Range` across frames, and editor refusal messages. Deferred for maintainer decision
  until after 6a.

**6a — Built-in styles (`skin.json`, agreed conditionally):**

- **Mechanisms** (on decorative, non-text parts such as `top_bar_centre`, `bottom_bar_strip`,
  `title_ornament`, `content_decoration`):
  1. **Emissive/glow overlay:** a small alpha-modulated overlay texture blended over the
     existing static WebP for smooth breathing or slow pulsing without rewriting 9-slice UVs.
  2. **Discrete frame swaps (optional):** 2–4 separate frame WebPs stepped on a timer (e.g.
     marquee chase bulbs), staying within the existing `64 MiB` total style texture budget.
- **Safety and readability:** built-in blink/flash rate is capped at `<= 2 Hz` (WCAG 2.3.1,
  enforced by unit test). Any animated part overlapping text computes the worst-case
  `theme_picture::Range` union across all states and frames so text stays at 4.5:1.

**6b — Player-made custom themes (`theme.json`, open — not decided, no code yet):**

- **Formats and slots:** animated **WebP**, **APNG**, and **GIF** on **Background** and
  **Buttons** (`play`, `regular`, `tab` × `normal`, `hover`, `pressed`). **The window icon stays
  static frame 0.**
- **Hard per-slot caps and refusal:**
  - **Background:** `<= 1920 px` long side, `<= 32` frames, `<= 64 MiB` total RGBA. Because the
    `64 MiB` RGBA cap binds simultaneously, a full `1920×1080` frame (~8 MiB) fits at most
    8 frames, while a full 32-frame animation fits at about `960×540`.
  - **Buttons:** `<= 512 px` long side, `<= 32` frames, `<= 16 MiB` total RGBA per button kind
    (`play`, `regular`, `tab`), for a `112 MiB` hard ceiling across a whole theme.
  - Existing `20 MB` file cap, `200 MiB` theme folder cap, `512 MiB` decode-memory estimate cap,
    worker-thread `catch_unwind`, and `picture-loading` crash marker all apply.
  - Files exceeding frame count, dimension, or VRAM caps are **refused with a clear `Reason`** in
    the editor (never silently downgraded to frame 0).
- **Timing and readability:** frame delays are floored at **`50 ms` (20 Hz max)**. Animated
  buttons compute the worst-case `theme_picture::Range` across all frames for their readability
  plate. The editor shows a caution note for rapid or high-contrast custom animations (matching
  Phase 2's opacity stance).

**Repaint cadence, hard stops, and two-stage weak-hardware governor:**

- **Focused cadence:** up to **15–20 Hz** (`50–66 ms` `request_repaint_after`) while focused and
  animating.
- **Hard stops (`0 Hz`, no repaint requested):** whenever `self.running()` (#6520), the window is
  unfocused or minimized, `NVF_LAUNCHER_SHOT` is active (frozen deterministically at `t = 0`),
  Theme Editor **Show** is on (for worn built-in styles), or no active animated part is present.
- **Two-stage governor (session-only; never silently rewrites `NVForever.ini`):** samples process
  CPU as a share of **one logical core** (process CPU time divided by wall-clock elapsed time via
  `GetProcessTimes` on Windows using the existing `Win32_System_Threading` feature, or
  `/proc/self/schedstat` / `getrusage` on Linux — zero new dependencies) and P95 **per-frame
  work time** (time spent updating and painting a single frame, not the interval between frames)
  over a `3 s` sliding window while animating:
  1. **Stage 1 (step down):** sustained CPU `> 5%` of one core or P95 per-frame work time
     `> 16 ms` drops cadence to **2 Hz** (`500 ms`, advancing by wall-clock elapsed time so
     playback speed stays consistent) and shows a tooltip note in the theme dropdown.
  2. **Stage 2 (pause):** still over threshold for another `3 s` at `2 Hz` pauses animations for
     the session, with a dropdown note and a **Re-enable** action.
- **Acceptance gate before enabling by default (#9517):** Phase 6a must measure idle CPU/GPU and
  frame time at `1180×760` on weak/integrated hardware (and a software renderer); if the cost
  cannot be kept small, Phase 6 stays closed.

**Player control and OS reduced-motion:**

- **One master switch:** the theme dropdown shows the Animations checkbox only when the
  displayed style has animated parts. Switching styles leaves the player's choice intact.
- **Phase 6a is opt-in:** a missing `[Launcher] Animations` key means off and stays unwritten.
  The checkbox saves an explicit `0` or `1`.
- **Future automatic default:** only after the performance gate above and a separate decision
  may a missing key enable playback. Windows must then respect `SPI_GETCLIENTAREAANIMATION`
  and Linux may default on under the same cost gate (no `zbus`/D-Bus per `deny.toml`).
  An explicit choice continues to override the automatic default.
- **Android untouched:** all new code stays behind the `desktop` feature.

### Tests

- Unit and property tests: the readability table on the built-ins (with their exceptions), Simple mode's
  derivation (unchanged inputs give the base; random inputs always pass the 4.5:1 pairs), name rules,
  theme.json round-trip with unknown and missing fields, INI round-trip for `custom:`, a missing or broken
  theme falls back to Classic, picture limits and rejections, the drop routing.
- Screenshots of custom themes (dark, light, hot pink, a 1:1 theme) through the screenshot aid
  (`NVF_LAUNCHER_SHOT`) on a test home. The ignored test `write_sample_themes` writes four sample themes
  (`NVF_THEME_SAMPLES=<home>/themes`), and `NVF_LAUNCHER_OPEN=theme-editor` or `theme-popup` opens the
  editor (with Show on) or the update popup for the shot. Phase 2's aid waits for the pictures to load (the shot fails with exit code 3 after 1200
  frames), and `NVF_LAUNCHER_OPEN=theme-editor-picture` opens the editor scrolled to its picture section,
  and `NVF_LAUNCHER_OPEN=theme-editor-font` scrolls to its **Heading font** section.
  `NVF_PICTURE_SAMPLES=<folder>` with the ignored test `floors_over_sample_pictures` prints each
  built-in's floor over each picture there. Test pictures are made by the tests; none are committed.
- Phase 3: the picture schema round-trips with unknown keys; the plate keeps 4.5:1 over the darkest and
  the brightest colour of test-made pictures, for every built-in's colours, with and without a tint, and
  is absent over a picture easy to read on; both lines of a big button keep 4.5:1 on it; themes without
  pictures draw exactly as before; the three kinds are dressed on a page and nothing else is.
- Phase 6 (6a agreed conditionally; 6b open): 6a checks the `<= 2 Hz` built-in flash ceiling, worst-case `Range` across
  states/frames, hard stops (`running()`, unfocused, minimized, `NVF_LAUNCHER_SHOT` frozen at
  `t = 0`), two-stage governor step-down/pause transitions, `[Launcher] Animations=0|1` INI
  round-trip, and measured `1180×760` idle cost; 6b checks per-slot cap refusals, the `50 ms`
  delay floor, and animated button worst-case plate contrast.
- Android untouched: `android()` and its test stay; all new code is behind the `desktop` feature.

## Left to the builder

- The exact step-shrinking and lightness-search details of Simple mode within the rules above.
- Where in the editor each control sits.
