# The Linux AppImage (#6630)

Players' guide: [docs/linux-appimage.md](../linux-appimage.md). This page is how it is built
and why. The plan was reviewed by five models in two passes and settled with the owner's
reviewer on 2026-12-09 (decisions R1-R15 below).

## What it is

`NVForever-x86_64.AppImage` is the Linux `.tar.gz`'s programs, unchanged, in an AppImage
type-2 file: the runtime (a small static ELF program) followed by a squashfs image of the
tree below [documented: docs.appimage.org, reference/format and reference/appdir]. The
release workflow's `appimage` job (release.yml) builds it with `tools/release/appimage.sh` from
the tarball that build.yml's `package` job packed.

```
AppRun                                         tools/release/appimage/AppRun
io.github.lootjunkieazza.NVForever.desktop     the real file (appimagetool writes X-AppImage-Version into it)
io.github.lootjunkieazza.NVForever.png         the icon (crates/nvf-launcher/assets/logo-256.png)
.DirIcon                                       made by appimagetool
usr/lib/nvforever/                             the tarball's contents (programs, wrappers, schemas, lang, notices)
usr/share/applications/<id>.desktop            a link to the root desktop file
usr/share/metainfo/<id>.appdata.xml            AppStream metadata, version and date from the tag
usr/share/icons/hicolor/{64x64,256x256}/apps/<id>.png
```

No library is bundled. The AppImage needs what the tarball needs: glibc 2.39 (the release's
floor, build.yml's "Linux glibc floor" step) and the libraries the programs link, checked at
build time against an allowed list from `readelf -d` (`ALLOWED_NEEDED` in appimage.sh), for
every ELF file in the tarball. They are libc,
libm, libgcc_s, the loader, libssl/libcrypto 3, libasound, libudev and libwayland-client
[observed 2026-12-24, readelf on the v0.10.2 tarball; the same as in v0.9.2]. An AppImage therefore runs on no more
systems than the tarball; it adds one file to start, a fixed path for shortcuts, and desktop
metadata for tools that integrate AppImages (R1).

## Build (tools/release/appimage.sh)

- appimagetool 1.9.1 and type2-runtime 20251108, downloaded and checked by pinned sha256.
  Both GitHub releases are mutable (appimagetool's files were re-uploaded on 2025-12-04
  [observed, GitHub API]), so the pin fails closed: the `appimage` job fails and the release
  goes out without the AppImage, with a warning in the run (R4). The pinned appimagetool
  reports git commit 8c8c91f [observed, `--version`].
- appimagetool runs as its own AppImage, unpacked afresh into the scratch folder from the
  sha256-checked file on every run (a tree left by an earlier run is never used, so a new pin
  never runs the old tool), no FUSE on the build machine, and so with its own `mksquashfs`
  and `desktop-file-validate`. The host needs `file`, `readelf` and
  `appstreamcli` (the job installs `file appstream`).
- `-n`: appimagetool's own AppStream check is off; the script runs
  `appstreamcli validate-tree --no-net` itself (any warning fails) and checks that the
  metainfo file is named after the desktop file, a rule `-n` also switches off.
- `--comp zstd`, `--runtime-file` the pinned runtime, `VERSION` from the tag (no `v`). The
  tag is checked first against `TAG_RE` (`v0.1.0` … `v0.10.2`, `v1.0.0-rc.1`), since it goes
  into `sed`, the metainfo and the desktop file.
- Besides `NEEDED`, no shipped ELF file may carry a `RUNPATH` or `RPATH` entry that leaves
  `$ORIGIN` (none does today [observed: no crate sets an rpath]). An entry with `..` is
  refused, and so is an empty one (`$ORIGIN:`): glibc then loads a library from the folder the
  program is started from [observed 2026-12-24, a test program with that RUNPATH].
- No update information is embedded: the launcher is the one updater (R3).
- The runtime is built into the file, so its notice and full licence texts
  (`tools/release/licenses/appimage-runtime/`: type2-runtime MIT, patched
  libfuse 3.15.0 LGPL-2.1 with a link to `patches/libfuse/mount.c.diff`,
  squashfuse 0.5.2 BSD-2-Clause, zstd BSD-3-Clause, zlib Zlib, mimalloc MIT,
  and musl MIT) are appended to the AppImage's `THIRD-PARTY-LICENSES.txt` with
  links to the pinned source (R12). `zstd`, `zlib`, `mimalloc`, and `musl` are
  noted as coming from the runtime build image without pinned versions in
  `install-dependencies.sh` / `src/runtime/Makefile`.

## AppRun

POSIX `sh`. The tree is always the script's own folder (`readlink -f "$0"`; AppRun stops with
a message when it cannot be found). The runtime runs `<mount>/AppRun`, so a normal start's
`$APPDIR` is that folder [documented: type2-runtime runtime.c @20251108]. `APPDIR`,
`APPIMAGE` and `ARGV0` are kept only when `APPDIR` resolves to it; otherwise they were
inherited (a shell started from another AppImage) and are dropped. AppRun then exports
`APPDIR` resolved, so the programs' checks compare like with like. `wrapper` is cleared
first, so nothing in the environment picks the program run, and a program or wrapper missing
from the tree stops AppRun with a message. Which program starts (R14):

| Opened as | Starts |
|---|---|
| `--launcher` / `--game` / `--viewer` / `--fnvtool` first | that program; the flag is dropped |
| the file itself under any name (`basename $ARGV0` = `basename $APPIMAGE`), or `AppRun` (an unpacked tree's) | the launcher |
| a link (to the file, or to an unpacked tree's `AppRun`) named `nvforever-launcher` / `nvforever-game` / `nvf-viewer` / `fnvtool` | that program |
| any other link name | a message, exit 2 |

The game and the viewer go through `nvforever.sh` / `nvf-viewer.sh`, which pass the shipped
schemas. AppImageLauncher's binfmt bypass sets `ARGV0` to the file's own path
[documented: AppImageLauncher `src/binfmt-bypass`, type2-runtime `runtime.c`], so link names
are best effort there and the flags are the documented way.

Before it starts a program AppRun compares `getconf GNU_LIBC_VERSION` with 2.39 and asks
`ldd` for missing libraries; a failure is written to stderr, to
`$XDG_STATE_HOME/nvforever/apprun.log` (`~/.local/state/nvforever/apprun.log` when that is
unset or not absolute), and, when stderr is not a terminal, shown with `notify-send`,
`zenity` (`--no-markup`) or `kdialog`, whichever exists (R8); `<`, `>` and `&` are left out of
the notice text, as a notice may read markup [hypothesis: notification servers and kdialog
may]. The log is never in `NVFOREVER_HOME`, which no separation check has looked at when
AppRun runs (it may lie in the game folder), and none is written when `HOME` is unset or
relative, or is the runtime's portable home (`<file>.home`, which may lie beside an AppImage
in the game folder). A FUSE failure happens in the runtime, before AppRun, and is not
covered.

## The launcher under the AppImage

- `update::appimage()`, looked up once at the launcher's start: the launcher's folder is
  `usr/lib/nvforever` under a tree with `AppRun`; mounted when `APPIMAGE` is set and
  `APPDIR` resolves to that tree, otherwise unpacked (an `APPIMAGE` inherited from another
  AppImage leaves an unpacked tree unpacked). `check_install` refuses both (an unpacked tree
  inside the game folder says so), and the start's `resume_interrupted` leaves the tree
  alone before it reads any update journal. The mounted one is updated as a file instead
  ("Self-update" below); an unpacked one is not updated, and the update window says so (R2).
  Its Release page button opens the release's own page (`html_url` from the release list),
  never `/releases/latest`, which leaves pre-releases out (news.rs).
- The DLSS card needs nothing of its own: the DLSS folder is an error off Windows, so there is
  no **Open dlss folder** button (install-layout.md).
- **Add Source** links (`nvforever://`, protocol.rs): the launcher registers the AppImage file as
  the program that opens them, never its own path in the mount, which goes away at exit and
  could later hold another user's program. A launcher in a mount without a known file registers
  nothing. As with two release folders, the launcher started last is the one links open.
- The Stable / Nightly switch works from a mounted AppImage (#9871): the nightly is the regular
  Linux `.tar.gz` unpacked into the per-user local data folder (`~/.local/share/nvforever/nightly`,
  or `$XDG_DATA_HOME/nvforever/nightly`), never inside the read-only mount. An unpacked
  `--appimage-extract` tree keeps the switch off and says why. See "Nightly channel from the
  AppImage" below.
- `[Launcher] Exe=` naming a program outside the AppImage: the launcher's NVForever.ini card
  says another NVForever build starts (R15). Saving a program inside the running AppImage's
  mount is refused: the mount path goes away when the AppImage closes, and is readable in
  `/proc/mounts`, so another local user could later put a file there [documented: the runtime
  `rmdir`s the mount point after unmounting, runtime.c @20251108]. The PROGRAM card names the
  AppImage file, not the mount path.
- The window's app id is the desktop id (`with_app_id`); eframe's x11 feature writes it as
  X11's `WM_CLASS` class too, so `StartupWMClass` is the id [hypothesis from the winit and
  egui-winit sources; check with `xprop WM_CLASS`].

## The game

`setup.rs`, `fnvtool paths` and `fnvtool install` check the game folder against
`fnv_install::running_exes` (`running_files`): the program itself always, and the AppImage
file as well when the program runs inside `$APPDIR` (compared resolved: the runtime builds
`APPDIR` from `TMPDIR` as given [documented: runtime.c @20251108]) and `APPIMAGE` is an
absolute path to a regular file. A stray `APPDIR` or `APPIMAGE` only adds a check, never hides
the program; an AppImage kept inside the game folder is refused as an unpacked release there
is (R7). `fnvtool paths` reports the program as `executable`.

Where it writes [observed 2026-12-09, v0.9.2 tarball and its AppImage, each with a fresh
`XDG_DATA_HOME`: the launcher in screenshot mode, then the game for 15 s]: the same files,
all in the home (`cache/gpu-budget.txt`, `cache/launcher-news.json`,
`cache/pipelines/build.txt`, `logs/`), nothing beside the programs or elsewhere; and
`fnvtool paths` gives the same home, INI, plugins, saves, logs, cache, mods and game.

## CI

- ci.yml `appimage` (when the AppImage's files or its workflows change, on a ready pull request
  or a push to main; a draft builds nothing, #9641): builds an AppImage
  from a stub tarball with the real script and starts it unpacked
  (tools/release/tests/test_appimage.py with `NVF_APPIMAGE_BUILD=1`); part of the required
  `ci` check. It downloads its two tools, so on main it runs for its own files only: an outage
  there must not turn every push red. A mounted start runs as well, `continue-on-error` until the runner's FUSE has
  a record.
- release.yml `appimage`, after `build`; `publish` waits for it but publishes without it
  when it failed or is switched off (`if: true` at the top of the job, on by default). A
  `dry_run` input builds everything and publishes nothing (no release, no
  tag): a test run must not publish, since every launcher is offered the newest release,
  pre-releases included (R13).

## Self-update (#9864)

`crates/nvf-launcher/src/update/appimage.rs` (`ImageFile`); the update window, the checks of the
download and the restart are the updater's own (launcher.md, "Updater"), with the AppImage file as
the thing replaced (`update::Place`).

- **Which file.** `APPIMAGE` with its links resolved, so a link to the AppImage goes on pointing
  at it. Its device and inode are read once at the start: when another file has the name later
  (replaced by hand, or by a second launcher), or none has, the launcher refuses and says so.
  It also refuses inside the game folder, and in a folder this user cannot write to.
- **Download.** The release's `NVForever-x86_64.AppImage`, checked against `SHA256SUMS.txt`, into
  the staging folder in the cache, as for an archive. It is not beside the file: a cut download
  leaves nothing in the player's folder. The free space of both folders is checked first.
- **Try-out.** The new file goes beside the old one as `<name>.nvf-new` (a hard link, or a copy
  where the file system has none or the cache is on another one), gets the old one's permissions
  and is run with `--game --version`: it has to mount, start and name the release's version
  within 60 s. AppRun shows no desktop notice then (`NVFOREVER_NO_NOTICE`); the update window
  quotes its last line.
- **Swap.** The old file gets a second name, `<name>.previous-v<version>`, and one rename puts
  the new one under the file's name; the folder is then synced. At every moment the name is a
  whole AppImage. A launcher closed before the rename leaves `.nvf-new` and a kept file of its
  own version, which the next start removes (`tidy`). Afterwards the older kept versions go.
  Programs still running from the old file keep it (the mount holds the inode).
- **Restart.** The launcher starts the file with `--updated`, without the runtime's variables of
  its own mount, and stays open until the new launcher has run for 2 s. When that one ends with
  an error first, the old version is put back and the message says so. This finds a
  launcher that cannot start; it does not find one that opens and then goes wrong, for which
  there is Roll back.
- **Roll back** is the same swap with the kept file.
- **Lock.** `flock` on the file's folder while files change, so that two launchers started from
  one AppImage do not do that together. It is on the folder and not in the home (R2's plan): two
  homes can share one AppImage. A file system without locks gives none, and the update goes on.
- **Known limits.** `room()` checks for `asset.size` with no extra headroom, and when the cache
  lies on another file system without hard links an update briefly needs room for a second copy
  in the AppImage's folder (plus the download in the cache). Across chained updates, the new
  launcher inherits the runtime's `fd 1023`, keeping the old mount alive until it closes (see
  "Later" below).

## Nightly channel from the AppImage (#9871)

`crates/nvf-launcher/src/channel.rs` (`Here`, `Build`) and `crates/fnv-install/src/home_location.rs`:

- **Where it lives.** The AppImage cannot write beside itself inside the read-only mount, so its
  nightly is unpacked into `~/.local/share/nvforever/nightly` (or `$XDG_DATA_HOME/nvforever/nightly`),
  even when the AppImage itself sits in a read-only folder. Moving the home folder (`copy_home`)
  skips the top-level `nightly/` directory so the nightly is neither copied nor lost.
- **Finding each other (`stable-appimage.txt` and `returns-to-appimage.txt`).** At start, the
  AppImage writes its own path byte-for-byte into `<nightly>/stable-appimage.txt` (updating it if
  the AppImage was moved or renamed). When a nightly that has a noted AppImage starts, it writes
  its manifest version into `<nightly>/returns-to-appimage.txt` (skipped when no manifest exists).
  The AppImage hands over at start only when `returns-to-appimage.txt` matches the installed
  nightly's manifest version, so an older nightly that cannot return to the AppImage is not
  entered automatically (the Game folder page switch still opens it).
- **Hand-over and broken-nightly retry.** `update::appimage::start` strips `APPDIR`, `APPIMAGE`,
  `ARGV0` and `OWD` before launching the other build so the nightly never mistakes itself for the
  AppImage. `update::appimage::came_up` waits synchronously up to 2 s for the launched build to
  stay alive; if it exits with an error before that, the current launcher stays open and reports
  why, and `why_not` tells the player whether the AppImage moved, the nightly has not opened yet,
  or the nightly is missing at its data-folder path.
- **Remove Nightly** checks `busy_program`, refuses a home inside `nightly/`, calls `guard_write`
  on both `nightly/` and the nightly cache folder, and deletes them while leaving `saves/Nightly`
  intact.

## Later

- Children the launcher starts (Tools tab, benchmark, FOMOD helpers, `xdg-open`) inherit
  the runtime's keepalive pipe and fd 1023 and keep the mount alive; close them and clear
  `APPIMAGE`/`APPDIR`/`ARGV0` for every child but the game.
- Reports: a `packaging` field (appimage, tarball, unpacked) after the NVForever-Data schema
  change (R10).
- Steam Deck (R6), start-up time from the squashfs, and the size: the v0.9.2 Linux tarball is
  527 MiB against the Windows zip's 118 MiB, mostly debug info.
