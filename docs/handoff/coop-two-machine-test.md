# Co-op over the internet on main: the two-machine test

Status: plan, 2026-11-29. Not yet run. Fill in the Results table as each test is done.

Why: the networking was ported onto main by #4901 and §17 on 2026-11-28
(docs/design/coop-networking.md §16, §17). Every two-machine result in that spec (§13
phase 4) was measured on the old branch builds 1a8d04168 and a392fa875, not on main. §16
says main needs "one two-machine run through the service before co-op is called working over
the internet on main". This file is that run.

## What you need

- **Machine H**, the desktop on the home network.
- **Machine G**, the laptop. It needs to be on **mobile data** (phone hotspot) for
  tests 2-7, and on the home network for test 1.
- Both machines built from **the same main commit**. Write it in the Results table. Build on
  each machine:
  ```
  cd engine
  cargo build --release --locked -p nvforever
  ```
  For test 7 also build the relay at the root: `cargo build --release --locked -p nvf-relay`.
- Both with the **same load order** (the join is refused otherwise: the load order hash,
  §17).
- **Co-op on** in Settings › Gameplay › Co-op on both, with **Co-op connection: Automatic**.
- Windows Firewall: the first time each machine hosts or joins, Windows asks whether
  nvforever.exe may use the network. **Allow it on Private and Public networks** (a hotspot is
  often Public). Write down if the prompt appeared and what was clicked: a cancelled prompt
  is a likely cause of a failed join, and that case has never been checked.
- A save to load on H (any save outside Doc Mitchell's house will do; the same save each
  time).

Run every game with **`NVF_REPORTS=0`** set (CLAUDE.md: a test run never sends player
reports).

## What to record from each join

Each game writes a run log `nvforever-<time>-<pid>.log` in NVForever's logs folder. After
each join, copy these lines from **both** logs into the Results table:

- `co-op connect: side=... path=... nat=... peer_nat=... ms=...`: one per join.
  - `path`: `lan`, `ipv6`, `open` (a router port or a public address), `punched` (a hole
    punched), `hosted-relay` (through `nvf-relay`), `peer-relay` (through another guest), or
    `none` (failed).
  - `nat`/`peer_nat`: `easy`, `hard`, `no-udp` or `unknown`. `ms` is the time to connect.
- On the host, the lobby screen's line for the guest, e.g. `(direct, 25 ms)`.
- After about 2 minutes of play, the `replication perf:` line on each side: on the host
  `desyncs N` and `players' drops N`; on the guest `snapshot lag avg` and `players' drops`.
- Any message the guest's Join screen showed if it failed (copy the words).

Pass for each test: the guest joins, both see each other move for 2 minutes, `desyncs 0` and
`players' drops 0` with 2 players. (With 3 players, a few desyncs on placed references are
the known open issue from #3723: note the number, it is not a fail.)

## The tests

Run them in order: each one checks one path, and a failure early explains later ones.

### 1. Same home network (baseline)

G on the home Wi-Fi.

1. H: load the save, pause, **Co-op › Create Lobby** (Private, no password). Note the code.
2. G: main menu › **Join Lobby** › Code tab, type the code, **Join**.
3. H: **Let In** when asked.

Expect `path=lan`. If this fails, stop: the rest will fail for the same reason.

### 2. Different networks, join by code

G on mobile data. Same steps as test 1.

Expect `path=open` (H's router opened the port) or `path=punched`, `nat=hard` on G. This is
the main result: **co-op over the internet on main**.

### 3. Different networks, no router port

As test 2, but start H with the router port mapping off:

```
$env:NVF_REPORTS = "0"; $env:NVF_COOP_PORTMAP = "0"
```

(or Settings › Co-op › Open router port automatically: Off). Expect `path=punched`. On the
branch this passed 3 out of 3, in 280-372 ms.

### 4. Different networks, the birthday punch only

As test 3, and on **both** H and G also:

```
$env:NVF_COOP_TEST_BIRTHDAY_ONLY = "1"
```

This turns the plain checks off, so only the birthday punch (256 extra sockets on the hard
side) can find a path. Expect `path=punched nat=hard peer_nat=easy` on G, taking 1-5 s. On
the branch this passed 4 out of 4.

### 5. Public lobby through the lobby browser

H: before Create Lobby set **Visibility: Public**, a Title and a **Password**. G (mobile
data): Join Lobby › **Browse** tab. Check:

- H's lobby is listed with its title, location, `1/6`, the lock.
- Opening the row and Join with the **wrong** password is refused with a message, and H is
  never asked.
- Join with the right password: H is asked, Let In, joined.

### 6. A third player relays

Three games: H hosts on the home network; a second game **R** joins from H's machine or
another home PC; G (mobile data) joins last with

```
$env:NVF_COOP_TEST_NO_DIRECT = "1"
```

which makes G ignore H's addresses, so it can only reach H through R. Expect on G
`path=peer-relay`, and in R's log `guest <n> cannot reach the host: relaying for it`. Leave R, and G should drop
or reconnect (note which).

### 7. A self-hosted relay (`nvf-relay`)

On H (or any machine with a forwarded UDP port):

```
.\target\release\nvf-relay.exe --listen 0.0.0.0:47961
```

Forward UDP 47961 on the home router to H and allow it in the firewall. On G put
`Relay=<home public address>:47961` under `[Coop]` in NVForever.ini
(docs/coop-self-hosting.md). Join as test 6 with `NVF_COOP_TEST_NO_DIRECT=1` on G and no
third player. Expect `path=hosted-relay`; nvf-relay prints `1 sessions` and the packets it
forwarded.

### 8. Both on hard NATs (expected to fail cleanly)

If a second mobile connection is available (two phones): host on one, join from the other,
no relay. The design says this **fails**: expect `path=none` and the guest's "Couldn't reach
the host from your network" message, not a hang or a crash. Then add `Relay=` from test 7
and expect `path=hosted-relay`.

## Results

| # | Date | Main commit | H network | G network | Firewall prompt | `co-op connect` (H / G) | Host's line | desyncs / drops | Result |
|---|---|---|---|---|---|---|---|---|---|
| 1 | | | home | home | | | | | |
| 2 | | | home | mobile | | | | | |
| 3 | | | home, no port map | mobile | | | | | |
| 4 | | | home, no port map | mobile | | | | | |
| 5 | | | home | mobile | | | | | |
| 6 | | | home + R | mobile | | | | | |
| 7 | | | home + nvf-relay | mobile | | | | | |
| 8 | | | mobile | mobile 2 | | | | | |

When 1-4 pass, update docs/design/coop-networking.md §16 ("Not run again") with the commit
and results, and the "On main" notes of docs/design/coop-lobby-browser.md for test 5.

Also worth running before #4999 (draft, another author) merges, since it changes which
addresses a game offers and when its sockets open: tests 1-3 again on its head. The owner
builds and runs that one (CLAUDE.md: sessions do not build other authors' pull requests).
