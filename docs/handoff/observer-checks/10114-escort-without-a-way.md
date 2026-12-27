# How far does an escort walk whose place has no way yet, and what does it do there?

Priority: P3
Needs: Tale of Two Wastelands, the AI observer, a game in which Rivet City's bridge was never
extended; a person walking beside Dad (moving the player to him by script put him back at his
starting place both times).
Spec: #10114; docs/spec-notes/packages.md §3.1 (No complete way to its place yet).

**Known.** With the bridge never extended the original gives Dad his escort package
0x0CA77B, and he walks it inside Vault 112 [observed: p82a_dad_leaves_the_pod_10114,
2026-12-26].

**NVForever now.** He keeps the package, walks to the dry ground nearest Rivet City's side of
the gap, stands there and goes on within 16 seconds of the bridge's navmeshes being enabled
[hypothesis].

**Steps.** MQ05 at stage 10 with the escort started; walk beside Dad out of the vault and the
garage towards Rivet City.

**Report.** Dad's package, position and cell every few seconds: whether he leaves the vault,
where he stops while the bridge is closed, and what he does once it is open.
