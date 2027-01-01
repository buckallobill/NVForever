# NVForever as an AppImage (Linux)

Every release has `NVForever-x86_64.AppImage` beside the Linux `.tar.gz` (#6630). Both hold
the same programs, and the launcher updates either one. The AppImage is one file to start; the
`.tar.gz` is a folder.

## Starting it

1. Download `NVForever-x86_64.AppImage` from the
   [releases page](https://github.com/LootJunkieAzza/NVForever/releases). Keep it in a folder
   of its own, **outside** the game folder: NVForever refuses to start from inside it.
2. Make it executable: `chmod +x NVForever-x86_64.AppImage` (or the file manager's
   Properties, "Allow executing file as program").
3. Run it. It opens the launcher.

The other programs start with a flag as the first argument:

```
./NVForever-x86_64.AppImage                   # the launcher
./NVForever-x86_64.AppImage --game --play     # the game (any nvforever option after --game)
./NVForever-x86_64.AppImage --viewer --help   # the asset viewer
./NVForever-x86_64.AppImage --fnvtool paths   # the command-line tool
```

A link to the file named `nvforever-launcher`, `nvforever-game`, `nvf-viewer` or `fnvtool`
starts that program too (`ln -s ~/Apps/NVForever-x86_64.AppImage ~/bin/fnvtool`). A link
with any other name starts nothing and says so. With AppImageLauncher installed, links
always open the launcher (it hides the link's name); use the flags there.

For Steam, add the AppImage as a non-Steam game. To start the game rather than the
launcher, put `--game` in its launch options.

## What the system needs

- x86_64 Linux with glibc 2.39 or newer (Ubuntu 24.04, Fedora 40, or newer), as for the
  `.tar.gz`.
- These libraries from the system, as for the `.tar.gz`: ALSA (`libasound.so.2`), udev
  (`libudev.so.1`), Wayland's client library (`libwayland-client.so.0`) and OpenSSL 3
  (`libssl.so.3`, `libcrypto.so.3`). When one is missing, or glibc is too old, the AppImage
  says which (a desktop notice, and a line in `~/.local/state/nvforever/apprun.log`, or
  `$XDG_STATE_HOME/nvforever/apprun.log`).
- FUSE, to open the file in place: most desktops have it. The AppImage brings its own FUSE
  library (it does not need `libfuse2`); it needs `fusermount3` (or `fusermount`), installed
  setuid, which is in the `fuse3` package. The usual AppImage advice to install `libfuse2`
  is for older AppImages and does not apply here [hypothesis: our runtime links libfuse3
  statically, tools/release/appimage.sh].

**Without FUSE** (some containers, or Steam installed as a Flatpak [hypothesis, untested]):
use the `.tar.gz`. Or unpack the AppImage once
into a folder of your own and start it from there:

```
mkdir -p ~/Apps/NVForever && cd ~/Apps/NVForever
/path/to/NVForever-x86_64.AppImage --appimage-extract    # makes squashfs-root here
./squashfs-root/AppRun                                  # the launcher; --game etc. as above
```

The launcher does not update an unpacked tree: unpack the new AppImage the same way. Do not
use the runtime's `APPIMAGE_EXTRACT_AND_RUN=1` on a machine others log in to: it unpacks to a
folder in the shared `/tmp` named after the file's checksum, and reuses that folder (and the
files in it) when it already exists, whoever made it, so another user could put a program
there that then runs as you [documented: type2-runtime 20251108 `runtime.c`].

## Updates

When a new version is out, the launcher's update window says so. **Update now** downloads the
new AppImage, checks it, starts it once to see that it runs on your system, and puts it in the
old one's place. Then the new launcher opens. The file keeps the name you gave it, so menu
entries and Steam shortcuts keep working. If anything goes wrong, the old version stays, or is
put back.

The version you had is kept beside the file, as `<the file's name>.previous-v<its version>`.
**Roll back** on the launcher's Game folder page swaps the two; the next update removes the
older one. You can delete the kept file when you do not want to go back.

The launcher cannot replace the file in a folder you may not write to (for example `/opt`), and
says so: download the new `NVForever-x86_64.AppImage` from the release page and put it in place
of the old one. An update needs free space for the new file, in its folder and in
`~/.cache/nvforever`.

The AppImage has no update information for AppImageUpdate, AppImageLauncher or Gear Lever
(their **Update** does nothing); update in the launcher, as above.
AppImageLauncher moves an AppImage it integrates into `~/Applications`: a shortcut made
before that points at the old place.

**Nightly builds** work from the AppImage too. On the Game folder page, switch **Build** to
**Nightly (experimental)** to download and unpack the regular Linux nightly `.tar.gz` into
`~/.local/share/nvforever/nightly` (or `$XDG_DATA_HOME/nvforever/nightly`). Nightly keeps its
saves apart under `saves/Nightly` and updates or rolls back in place. Switch back to
**Stable** to reopen the AppImage; if you moved or renamed the AppImage, start it once from
its new location so Nightly learns where it is. **Remove Nightly** deletes the nightly folder
and its cache while keeping its saves. Moving the home folder skips `nightly/`. A tree
unpacked with `--appimage-extract` still has the switch off and says why.

## Add Source links

The launcher makes itself the program that opens `nvforever://` links (a website's **Add
Source** button). From the AppImage that is the file itself, so start it once after moving or
renaming it. An AppImage in `/tmp` is not registered.

## Saves, settings and mods

They are not in the AppImage. The AppImage and the `.tar.gz` share one home:
`~/.local/share/nvforever` (or `$XDG_DATA_HOME/nvforever`, or the folder chosen under **Home
folder** on the launcher's Game folder page, or `NVFOREVER_HOME`). Moving from
the `.tar.gz` to the AppImage needs nothing. If the home's `NVForever.ini` names a game
program (`Exe=` under `[Launcher]`, the launcher's NVForever.ini card) from another build,
that one starts. The launcher says so; empty the box to play the AppImage's own version.

A folder named like the file plus `.home` beside it (`NVForever-x86_64.AppImage.home`)
becomes `$HOME` for the AppImage, and with it the home's place (unless
`XDG_DATA_HOME` or `NVFOREVER_HOME` is set). A `.config` folder moves only
`$XDG_CONFIG_HOME`, which NVForever does not use [documented: the runtime's source,
type2-runtime 20251108 `runtime.c`].

## Steam Deck

The AppImage is untested on the Steam Deck. Use the `.tar.gz` there.
