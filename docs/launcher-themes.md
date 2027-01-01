# Make your own launcher look

The launcher comes with three themes and four styles, and lets you make your own themes. Nothing here changes the game
itself: its menus keep their own colours.

## The built-in themes

[design: `docs/design/launcher-themes.md`, #6749] The theme dropdown sits under the **NVForever**
title at the top left of the launcher, beside **Launcher**. It offers:

- **Classic**: gold on dark blue, the default.
- **Mojave amber** and **Phosphor green**: square corners, capital headings, a soft glow and
  optional scanlines.

**Scanlines** in the same dropdown (**Off**, **Subtle**, **Strong**) draws lines across the window
like an old monitor, or only across the page's screen while a style is on. It works in themes that offer scanlines and is greyed in the others.

The built-in themes never change: your own themes are copies.

## Styles

[design: `docs/design/launcher-custom-themes.md` "Phase 4", #6949] A theme is colours. A style is a look:
metal, enamel, neon, frames and icons. **Styles** in the theme
dropdown offers four by the artist Certified Unlucky:

- **Riveted Metal**: rusty riveted plates and a dark screen in a metal frame.
- **Atomic Radio**: teal and cream enamel, chrome lines and glowing tubes.
- **Desert Dusk**: teal rust, neon and the desert at dusk behind the page.
- **Roman Crimson**: crimson marble, fluted columns, aged bronze and a worn mosaic behind the page.

Tick one to turn it on and click it again to turn it off. None is on until you pick one. All four were
made to match **Mojave amber** and work with every theme, your own too: theme and style meet half way. The
style's lines and icons take on your theme's accent, and your theme's colours lean a little to the style
while it is on. Glowing tubes, bulbs and neon signs keep their own colours. Your theme itself is not changed:
turn the style off and its colours are back.

While a style is on, your own theme's background and button pictures rest; its colours and window icon
stay. If the launcher closed while loading a style, that style is off at the next start: click it to try
again. You cannot add styles of your own.

## Make a theme

[design: `docs/design/launcher-custom-themes.md`, #6949]

1. Open the theme dropdown and pick **Customise…**. The theme editor opens with a copy of the theme
   in use and a name you can change in **Name**. **Author** is optional.
2. Pick **Simple** or **Advanced**:
   - **Simple**: choose a **Background** and an **Accent**. The launcher works out every other
     colour from them so text stays readable. If text cannot be read well enough on your
     Background, the launcher uses a slightly lighter or darker one and the editor says
     "adjusted for readability".
   - **Advanced**: every colour has its own picker and hex box (`#RRGGBB`), plus **Corners**,
     **Headings in capitals**, **Glow around the open page** and **Offer scanlines**.
3. Turn on **Show** to see your colours across the whole launcher while you edit.
4. Press **Save & Apply** to keep the theme and use it.

Closing the editor without saving puts the launcher back as it was.

A theme's name can have up to 40 characters. It cannot use `; # = [ ]`, start with a dot, or be
the name of a built-in theme.

## Readable colours

[design: `docs/design/launcher-custom-themes.md` "Readability"]

- Simple mode keeps text readable, except colours you changed by hand in Advanced: those stay as
  you set them, and the editor names them if they have become hard to read.
- In Advanced you can pick anything. A colour pair that is hard to read is marked **Hard to read**
  (or **Dim** for a milder warning, such as a dim accent that could stand out more); hover over the mark to see which pair.
  **Save & Apply** on a hard-to-read theme asks "Text is hard to read. Save anyway?".
- The theme editor always draws in its built-in theme's colours, and the theme dropdown switches
  to them whenever the colours on screen are hard to read (also while **Show** previews them), so
  you can always get back.

## Add a background picture

[design: `docs/design/launcher-custom-themes.md` "Pictures", #7077]

1. In the theme editor pick **Advanced**: **Background picture** is the first section.
2. Give it a picture, one of these ways:
   - **Choose…** opens the system's file dialog (or a box for the path, where Linux has none).
   - Type or paste the picture's full path in the box and press **Use**.
   - Drop the picture on the editor.
   - Put the file in the theme's folder (**Open this theme's folder**) and pick it under **In this
     theme's folder**; **Refresh** reads the folder again.
3. **Fit**: **Cover** fills the window and cuts what sticks out, **Contain** shows the whole picture
   with bars in the background colour, **Stretch** fills the window and changes the picture's shape.
   With **Cover**, **Position** says which part stays in view: **Left**, **Centre** or **Right**, and
   **Top**, **Middle** or **Bottom**.
4. **Panels**: **Even** lets the picture show evenly through the page and the bars. **Behind items** puts
   a backing only behind what the launcher draws, and the picture shows at full strength everywhere
   else: the gaps between cards, the sidebar's empty space, round the text of the top and bottom bars.
   A theme made before there was this choice keeps **Behind items** until you change it.
5. **Panel opacity** sets how solid the panels are, in both, from 0 % to 100 %. A new picture starts at
   40 %. Words drawn over the picture have a soft outline in the panels' colour, like film subtitles, so
   they read at a low opacity too. If the picture and your colours still make them hard to read, the
   editor says "Text may be hard to read over this picture. A higher opacity helps."; the choice is yours.
   **Box opacity** does the same for the boxes in the pages (a new picture starts at 60 %) and **Button
   opacity** for tabs, buttons, dropdowns and text boxes (70 %). Gold and red buttons, buttons with a picture
   of their own, opened lists, dialogs and the theme editor stay solid. A theme made before there were
   these two keeps solid boxes and buttons until you move a slider.
6. **Save & Apply** copies the picture into the theme's folder (as `background.png`, `.jpg` or
   `.webp`) and keeps it with the theme. **Remove** takes it off; the launcher's own copy goes to the
   bin when you save.

- Pictures are PNG, JPEG or WebP, up to 20 MB, at most 16384 pixels a side and 64 megapixels. Bigger
  pictures are refused; large ones are shrunk to 3840 pixels on the long side. An animated picture
  shows its first frame. iPhone HEIC photos need converting first.
- Colours are taken as sRGB: a wide-gamut phone photo may look a little washed out.
- A picture that cannot be used says why in the editor, and the theme dropdown's tooltip says
  "Background picture not shown." with the reason. The theme's colours are drawn without it.
- The copied file keeps its photo data (camera, date, place where it was taken). Check a picture
  before you share a theme folder.
- Any picture on your PC works. Only share a theme if you may share its pictures. NVForever itself ships
  no pictures from the games (LEGAL.md).

## Add button pictures and a window icon

[design: `docs/design/launcher-custom-themes.md` "Pictures", #7134]

In the theme editor's **Advanced** mode, under **Background picture**, **Button pictures and window
icon** has a row for each picture. Give a row a picture the same ways as the background (**Choose…**,
or a path and **Use**).

- **Play button**, **Regular buttons** (Open folder, Cancel, Apply and the like) and **Tabs** (the
  sidebar and the Settings tabs) each take a picture. Each can also have a **hover** and a
  **pressed** picture; without them the picture gets a light tint on hover and a dark one when
  pressed. The picture is stretched to the button.
- The red and gold buttons, dropdowns, menus and dialogs keep their own look.
- The label sits on a plate in the button's colour, only as solid as it needs to be to stay
  readable (4.5:1). On a picture that is easy to read on, there is no plate.
- **Window icon** replaces the launcher's icon, in the title bar and the taskbar, while the theme
  is in use. The launcher opens with the NVForever icon and shows yours as soon as it has loaded.
  Without one the NVForever icon is back. Some Linux desktops (Wayland ones) do not let
  a program set its window icon; there it stays NVForever's. The logo in the top bar does not change.
- **Show** draws the pictures across the launcher while you edit; **Save & Apply** copies them into
  the theme's folder (`button-play.png`, `button-play-hover.png`, `icon.png` and so on).
  **Remove** takes one off (removing a button's own picture takes its hover and pressed pictures
  too).
- PNG, JPEG or WebP, up to 20 MB. Button pictures are shrunk to 1024 pixels on the long side, the
  icon to 256.

## Add a heading font

[design: `docs/design/launcher-custom-themes.md` "Phase 5", #9516]

In the theme editor's **Advanced** mode, under **Button pictures and window icon**, **Heading font**
lets you set a custom TTF or OTF font for the launcher's headings, the same ways as the background
picture:

- **Choose…** opens the system's file dialog (or a box for the path, where Linux has none).
- Type or paste the font's full path in the box and press **Use**.
- Drop a `.ttf` or `.otf` font file on the editor.
- Put the file in the theme's folder (**Open this theme's folder**) and pick it under **In this
  theme's folder**; **Refresh** reads the folder again and reloads the font.

- It replaces the launcher title in the top bar, page headings, and sidebar labels. Body text,
  dialogs, menus, the editor itself, news titles, and the Mods page heading keep the system font.
- Files must be TTF or OTF, up to 2 MB, and count toward the 200 MB theme folder limit.
- Missing letters fall back to the system font letter by letter. A file that cannot be read or is too
  large shows a message in the editor and falls back to the system font without crashing.
- The editor shows a live preview line once loaded. Turn on **Show** to preview it across the
  launcher; **Save & Apply** copies it into the theme's folder (`heading-font.ttf` or `.otf`).
  **Remove** clears it and moves the launcher's copy to the bin when you save.

![Launcher Home page with a custom heading font applied](images/launcher-heading-font-home.png)

![Theme Editor in Advanced mode keeping the system font](images/launcher-heading-font-editor.png)

*Example screenshots using the open-licensed `Noto Serif ExtraBold` test font (SIL OFL 1.1; not
bundled): the top-bar title, page heading and sidebar labels switch to the custom font while body
text, cards, buttons and the Theme Editor stay on the system font.*

## Change, rename or delete a theme

While your theme is in use, the dropdown has **Edit <name>…**. Close the editor before switching
themes: the dropdown's themes are greyed while it is open.

- **Rename**: change **Name**, then **Save & Apply**.
- **Revert to <built-in>** puts back the colours and look of the built-in theme yours was made
  from. Nothing is saved until **Save & Apply**.
- **Reset** beside a colour in Advanced (it works for colours you changed by hand) works that colour
  out again from the Background and Accent.
- **Delete** asks first, then moves the theme to the system's bin (the Recycle Bin on Windows).
  If the bin cannot take it, the launcher asks again before deleting it for good. Deleting the
  theme in use switches the launcher to its built-in theme first.

## Get back to a built-in theme

- Pick **Back to …** at the end of the theme dropdown (shown while your own theme is in use): it switches
  to the built-in theme yours was made from. Your theme is kept.
- Or pick any theme in the list above it.
- By hand: with the launcher closed, set `Theme=classic` under `[Launcher]` in `NVForever.ini`
  (in `Documents\My Games\NVForever` on Windows, `~/.local/share/nvforever` on Linux, or
  under `NVFOREVER_HOME` when it is set). An empty `Style=` there turns the style off.

## Where themes are kept

[design: `docs/design/launcher-custom-themes.md` "Where themes live"] Each theme is a folder in
the launcher's home: `Documents\My Games\NVForever\themes\<folder>` on Windows,
`~/.local/share/nvforever/themes/<folder>` on Linux. The folder is the theme's name, with any
character a folder name cannot hold replaced by `-`. **Open this theme's folder** in the editor
opens it (an unsaved theme is saved first, after asking).

Themes are kept when the launcher updates. If an update changes how your theme is drawn so that
it may not look right, a message shows once for that theme: **Switch to <built-in>**, **Open the
editor** or **Keep it**. It also shows for a theme file that is missing colours.

Sharing themes between computers is not supported yet.

## The theme file

Each folder holds `theme.json`. Editing it by hand is possible: start from a file the launcher
saved, keep colours as `#RRGGBB`, and open the theme dropdown afterwards (the launcher reads the
themes folder again then, and applies the theme in use). A file it cannot read is skipped (the launcher
says so when it starts). Abbreviated, not a complete file:

```
{
  "version": 1,
  "name": "Hot Pink",
  "based_on": "classic",
  "mode": "simple",
  "simple": { "background": "#FF69B4", "accent": "#7A1FA2" },
  "palette": { "bg": "#FF69B4", "text": "#010102", "gold": "#7A1FA2" },
  "look": { "corner": 4, "upper_headings": false, "glow": false, "scanlines": false },
  "picture": { "file": "background.png", "fit": "cover", "position_x": "centre", "position_y": "middle", "panels": "even", "panel_opacity": 40, "box_opacity": 60, "button_opacity": 70, "copied": true }
}
```

Colours missing from the file come from the built-in theme in `based_on`. In `picture`, `file` is a
file in the theme's own folder, `fit` is `cover`, `contain` or `stretch`, `position_x` is `left`, `centre` or
`right` and `position_y` is `top`, `middle` or `bottom` (for Cover), `panels` is `even` or `items`, and
`panel_opacity`, `box_opacity` and `button_opacity` are the opacities in percent, drawn as asked (without
the last two, boxes and buttons are solid). `copied` marks a file
the launcher copied there, the only kind it ever replaces or deletes.

## What themes do not change

- The game's own menus and HUD.
- The body font and the NVForever logo (a custom theme can change the heading font in Advanced mode).
- The Android launcher, which stays Classic.
