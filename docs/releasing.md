# Releasing

How a stable release is built and published. The nightly channel is separate:
[design/nightly-channel.md](design/nightly-channel.md).

## Before the tag (#7892)

CI runs unit tests only: it has no game data, so it runs no smoke scenario. A stable
release is cut from a commit the run on main passed on (`tools/smoke/main_run.py`,
[development.md](development.md), "The run on main"): its last record in
`<state>/runs.jsonl` is for that commit and selection `all`, with no failed scenario, or
each failure it lists is named in the release's notes as a known problem. A nightly needs
no such run (design/nightly-channel.md: "CI green, nothing more").

## Steps

1. Write the release's notes in `tools/release/notes/<tag>.md` (for example `v0.9.3.md`).
   They describe what changed; the note on code signing is not written there, the workflow
   appends it (below).
2. Push the tag (`v*`), or run **release** by hand from the Actions tab and name the tag.
   `.github/workflows/release.yml` calls `.github/workflows/build.yml`, which builds
   `fnvtool` and the launcher (`tools` job) and `nvforever` and `nvf-viewer` (`engine` job)
   for Windows and Linux and packs the archives (`package` job); release.yml then publishes
   them as a pre-release with `SHA256SUMS.txt` (`publish` job). The nightly workflow calls
   the same `build.yml` (#7914), so a change to the build reaches both channels.
3. The publish job's release body is the tag's notes followed by one of the footers in
   `tools/release/notes-footer/`: `windows-unsigned.md` when there is no signing
   certificate, `windows-signed.md` when there is one.

## Code signing of the Windows programs (#6163)

The package job signs `nvforever-launcher.exe`, `nvforever.exe`, `nvf-viewer.exe` and
`fnvtool.exe` with Authenticode (`signtool`, SHA-256, an RFC 3161 timestamp) before they are
zipped, **only when the repository has a certificate in its secrets**. Without one the step
logs "Code signing skipped" as a notice and the programs ship unsigned, as every release up
to v0.9.2 did.

Whether to get a certificate, and which kind (an OV or EV certificate, a free open-source
signing programme, a cloud signing service), is the owner's decision; none is set today.

Repository settings (Settings → Secrets and variables → Actions):

| Name | Kind | What it holds |
|---|---|---|
| `WINDOWS_CERT_PFX_BASE64` | secret | the code-signing certificate and its private key as a `.pfx` (PKCS #12) file, base64-encoded. PowerShell: `[Convert]::ToBase64String([IO.File]::ReadAllBytes("cert.pfx")) \| Set-Clipboard` |
| `WINDOWS_CERT_PASSWORD` | secret | the `.pfx` file's password (leave unset if it has none) |
| `WINDOWS_TIMESTAMP_URL` | variable, optional | the RFC 3161 timestamp server; default `http://timestamp.digicert.com`. Use the one your certificate's issuer names |

Notes:

- `release.yml` and `nightly.yml` both pass the two secrets to `build.yml` by name, so
  setting them signs nightlies too (docs/design/nightly-channel.md §4).
- The secrets reach the package job's Windows signing step only, and the publish job sees
  whether `WINDOWS_CERT_PFX_BASE64` is set (to pick the notes footer), never its value. The
  build jobs, which run every dependency's build script, get neither (#1999).
- The `.pfx` is written to the runner's temporary folder and deleted after signing; the step
  then runs `signtool verify /pa` on the four files and fails the release if any check fails.
- [documented: CA/Browser Forum Baseline Requirements for Code Signing Certificates] Since
  June 2023 a publicly trusted code-signing certificate's private key must be kept in
  hardware (a token or a cloud HSM), so a newly issued OV or EV certificate usually cannot
  be exported as a `.pfx`. [hypothesis] The `.pfx` secrets suit a certificate whose
  provider allows it; a hardware token, a cloud key vault or a signing service (Azure
  Trusted Signing, SignPath's open-source programme) needs its own step in place of this
  one, at the same place in the package job.
- A newly signed program can still meet a SmartScreen warning until the certificate has
  built up download reputation.

## DXC, the DX12 shader compiler (#10259)

On DX12 the game compiles its shaders with `dxcompiler.dll` when the file is beside
`nvforever.exe`, and with Windows' own FXC otherwise. FXC takes seconds per pipeline, so a
start without DXC comes up on a mostly flat view (#10259, measured there). The owner decided
on 2026-12-27 to ship DXC once its licence was confirmed. Microsoft's ready-made DLL is not
shipped (its terms could not be confirmed). The project builds the DLL itself from the
NCSA-licensed source; `dxil.dll` is not needed.

1. **Build it, by hand:** Actions → **dxc** → Run workflow (`.github/workflows/dxc.yml`).
   It checks out microsoft/DirectXShaderCompiler at the tag and full commit pinned in
   `tools/release/dxc/dxc.json`, with its submodules, checks that the tag still names that
   commit, and builds the `dxcompiler` target only (x64, Release, the project's predefined
   CMake cache, with its tests and the DXBC converter turned off). The artifact `dxc-<tag>` holds `dxcompiler.dll`, `dxcompiler.dll.sha256`,
   `BUILD-INFO.txt`, `LICENSE.TXT` and `ThirdPartyNotices.txt`. No secrets. It is not one
   of the checks and runs on nothing else.
2. **Pin its checksum:** put the SHA-256 from `dxcompiler.dll.sha256` in
   `dxcompiler_sha256` in `tools/release/dxc/dxc.json`, in a pull request.
3. **Keep the file where the builds find it:** the artifact expires after 90 days, so the
   zip must be kept somewhere lasting. Then set the repository variable `DXC_URL` (Settings →
   Secrets and variables → Actions → Variables) to the zip's download address. Where to
   keep it (for example an asset of a release of its own) is for the owner to decide.
4. From then on `build.yml`'s package job, and so release.yml, nightly.yml and profiler.yml,
   fetches the zip, checks `dxcompiler.dll` against the pinned checksum, signs it with the
   programs when there is a certificate, and puts it in the Windows zip beside the exe with
   `DXC-LICENSE.TXT` and `DXC-ThirdPartyNotices.txt`. `THIRD-PARTY-LICENSES.txt` names them.

What the step does when something is wrong (`tools/release/dxc.py stage`):

| Case | Result |
|---|---|
| `DXC_URL` unset, or the zip has no `dxcompiler.dll` | a warning in the run; the package ships without DXC (DX12 on FXC) |
| no checksum pinned, no file | a warning; ships without DXC |
| a file, but no checksum pinned | the build fails: nothing unchecked is shipped |
| a file that does not match the pinned checksum | the build fails |
| a file without its licence texts | the build fails |
| the download itself fails | the build fails |

To update DXC: change the tag and commit in `dxc.json`, set `dxcompiler_sha256` to `null`,
run **dxc**, and go on from step 2. `WGPU_DX12_COMPILER` (wgpu's own variable) still
overrides the choice on a player's machine; `fxc` forces the old compiler.
