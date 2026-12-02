# SC-1a sizing: one Meeting Hub relay (contract SC-1, sections 5, 9 and 12 P23)

Status 2026-12-01: measured on one Windows PC with the load generator on the same machine (the Linux lab build
for VM 250 could not be made from this session). The numbers below are therefore a lower bound for a dedicated
Linux relay, and the 10,000-person run is a failure-mode measurement, not a capacity figure.

## What changed (SC-1a)

- Presence fan-out: one `presence` or `person` event is kept once in a log; each session takes it as a range
  before its own next event (same order as before) and answers presence alone at most every
  `max(0.25 s, sessions / 2000)` seconds (5 s at 10,000 sessions). A sign-in no longer pushes into every session
  and no longer wakes every waiting poll.
- Per-person index of live peers and sessions: presence, devices, copy detection, direct messages and invitations
  cost the person's own rows, not a scan of every session.
- hello: `people` and `online` come from a snapshot shared for 2 s and written as text; the new session hears every
  change after the snapshot. `unread` reads only the caller's conversations.
- Connections: `max_connections` (default 20,000, kept below the open-file limit minus 1,024); more are answered
  `503 {"error": "the relay is at its connection limit; try again shortly"}` with `Retry-After: 2`.
- Saves: above 4 MiB, a save writes one checksummed journal segment (`journal/NNNNNNNNNN.json`) of what changed;
  state.json is rewritten whole at the first save after a start, when the segments reach half its size, and at a
  clean stop. MR-1 standbys copy `journal/` with the replica set.

## Sizing table

Machine: the development PC (Windows, build 10.0.29712, at least 16 logical cores; generator and relay on the same host, loopback TLS, every request a new
mutual-TLS connection). Relay: `cargo build --profile lab --locked --features dev-license`. CPU is percent of one
core; memory is the relay's resident set. Requests/s counts the answered DM, status, join, call chat and leave
requests of the measured window (inbox polls and hellos not included).

| Run | Build | People (org) | Sign-in burst | Rate per person | Requests/s (all kinds) | DM p95 | DM delivery p95 | Sign-in burst p95 | Hello answer | Relay CPU mean / max | Relay memory max / end | Result |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| A | before (42e8480e9) | 2,000 | 2,000 into an empty org | 0.5/s | 1,040 | 2.2 s | 3.1 s | 21.7 s | 640 KB mean, 1.3 MB max | 628% / 1025% | 3.26 GB / 1.48 GB | 913 DMs not delivered in the window |
| B | after (1b660abe0) | 2,000 | 2,000 into an empty org | 0.5/s | 1,056 | 2.1 s | 4.9 s | 1.2 s | 1.2 KB (snapshot taken early in the burst; the rest arrive as events) | 720% / 1315% | 1.18 GB / 0.82 GB | 226 DMs not delivered in the window |
| C | after | 5,000 | 2,000 into 3,000 online | 0.05/s | 392 | 11.4 s | 36 s | 4.6 s | 2.3 MB mean, 3.0 MB max | 660% / 1787% | 8.7 GB / 0.83 GB | about 2,500 connections refused by the Windows listener, 131 hellos reset |
| D | after | 10,000 | 2,000 into 8,000 online | 0.05/s | 93 | 22.9 s | 103 s | 21.9 s | 5.6 MB mean, 6.1 MB max | 505% / 2029% | 17.7 GB / 1.19 GB | failed: timeouts, refused connections, sessions ended (410) |

Not run: the "before" build at 5,000 and 10,000 people (run A already shows it cannot hold a 2,000-person burst).

## Published limits (contract P23)

| Limit | Value | Evidence |
|---|---|---|
| Organization size one relay holds (`ORG_PEOPLE_MAX`) | 10,000 (unchanged; NOT supported by this measurement) | run D failed on this machine |
| Sessions per relay (`max_connections`) | 20,000 connections | default; refusal tested by unit tests, not under load |
| Replication throughput | not measured | needs two relays |

The license limit stays at 10,000 because the contract forbids lowering it without saying so: the measurement
here does not support 10,000 people on one relay.

## What bounds it, and the recommended amendment

The sign-in burst is bound by bytes, not by the relay's lock: at 10,000 people every hello answer carries the whole
organization (5.6 to 6.1 MB), so a 2,000-person burst moves about 12 GB of JSON through TLS, and the relay holds each
answer's text and its TLS records while it is written (17.7 GB peak in run D). Run B shows the lock-side fix works
(21.7 s to 1.2 s at 2,000) while the answer is small.

Recommended amendment to SC-1 (section 8, wire changes): an optional `people_since` on hello (the directory version
the device holds), answered with only the entries changed since; apps that do not send it keep the full list. Until
apps send it, measure on a dedicated Linux relay (VM 250) with the generator on another machine before raising or
publishing a capacity figure.

## Linux, VM 250 (8 vCPU, 8 GB; generator on the PC; runs by the integrator)

| Build | People | Burst | Requests/s | DM p95 | DM delivery p95 | Sign-in burst p95 | Hello answer | Peak memory | Undelivered DMs |
|---|---|---|---|---|---|---|---|---|---|
| before 42e8480e9 | 2,000 | 2,000, empty org | 705 | 4.35 s | 5.8 s | 24.4 s | 1,282 KB | 3.43 GB | 1,479 |
| after 5bcce1175 | 2,000 | 2,000, empty org | 764 | 4.31 s | 6.5 s | 1.27 s | 1.2 KB | 1.31 GB | 291 |
| after 5bcce1175 | 5,000 | 2,000 into 3,000 online | 352 | 13.3 s | 27.7 s | 12.6 s | 2,969 KB | 3.5 GB | 1,308 (and 410s) |

The 1.2 KB answers of 5bcce1175 were a defect, found by the Python conformance suite (`test_presence_status`): the
people lists were shared for 2 s, so in a burst into an empty organization every hello read the list of the first
one (nearly nobody) and learned everyone else from presence events. Apps that apply presence events (the Hub
does) ended with the same state, but the hello answer was not the state of that moment. Fixed in 19bff679f: the
shared lists are patched with every person the presence log named since they were made, so each hello's lists are
those of its moment (as before SC-1a), and the full build runs every 30 s or after a change no event carries. With
that, all 494 Python conformance tests pass against the Rust relay (11 skipped). A burst into an empty organization
now carries the real lists again (about 0.5 to 1.2 MB at 2,000).

## people_since (SC-1a amendment to contract section 8; Hub client done, iPhone and Android to follow)

- Every hello answer carries `people_version` (text, opaque to apps).
- A hello may send `people_since: <the people_version of the lists the app holds>`. The answer then has
  `people_delta: true`, and `people` and `online` name only the people whose entry or online row changed since
  that version. Absent, unknown, from another relay process (a restart), another organization of the viewer, or
  ahead of the relay: the whole lists and no `people_delta`, exactly as before.
- What an app keeps: the `people` list and the `online` list by principal, and the `people_version` of the last
  hello whose lists it applied (keep it only while it keeps the lists; drop it when the lists are dropped).
- What an app does with a delta: replace each named `people` entry; a named entry with `online: false` leaves the
  `online` list; replace or add each named `online` row; everything not named stays. Presence and person events
  keep applying between hellos as today.
- Hub: `src/meet_client.py` (`PresenceLink.people_version`, `MeetNetwork.on_hello`), tests
  `tests/test_meet_people_since.py`. iPhone (`ios/`) and Android (`android/`): the same three steps in their
  presence clients, next slice.
- Limit, measured: the version names this relay process, so the burst after a relay restart still carries the
  whole lists; deltas help reconnects while the relay stays up (a network change, a relay too busy to answer).
  Making versions survive a restart (persisting them with state.json) is the next step if restart bursts must also
  be small.

## Other fixes from the Linux runs (19bff679f)

- A session no longer ends (410) because its poll answered late on a busy relay: its `last_seen` moves when the
  poll answers, not only when it starts, so SESSION_TIMEOUT counts from the answer.
- Hello answers being written share at most 512 MiB of text (`HELLO_BYTES_MAX`; one larger answer still goes
  alone), so a burst at 10,000 people no longer holds gigabytes (run D held 17.7 GB).

## Linux, VM 250, d3fb365fa (8 vCPU, 8 GB; generator on the PC; 60 s, 8 generator processes)

| Build | People | Burst | Rate per person | Requests/s | DM p95 | DM delivery p95 | Sign-in burst p95 | Hello answer | Errors | Undelivered DMs | Peak memory | Relay CPU |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| before 42e8480e9 | 2,000 | 2,000, empty org | 0.5/s | 705 | 4.35 s | 5.8 s | 24.4 s | 1,282 KB | | 1,479 | 3.43 GB | |
| after d3fb365fa | 2,000 | 2,000, empty org | 0.5/s | 747 | 4.0 s | 5.9 s | 2.7 s | 1,282 KB (correct lists) | 0 | 278 | 1.23 GB | 555% |
| after, people_since | 3,000 | 1,000 into 2,000 online | 0.1/s | 500 | 7.0 s | 11.2 s | 0.88 s | 1,551 KB | 4 | 273 | 1.53 GB | 542% |
| after | 5,000 | 2,000 into 3,000 online | 0.05/s | 360 | 13.5 s | 25.5 s | 13.8 s | 3,215 KB | about 2,500 timeouts, 210 sessions ended (410) | 880 | 2.8 GB | |
| after, people_since | 5,000 | 2,000 into 3,000 online | 0.05/s | 397 | 13.9 s | | 3.4 s | 2,826 KB | about 1,800 timeouts, 180 sessions ended (410) | 871 | 2.84 GB | |

The 10,000-person runs were not made: 5,000 already fails.

## Conclusion

- On 8 vCPU and 8 GB, one relay holds about 2,000 to 3,000 people at these stress rates, with degraded latency (DM
  p95 4 to 7 s); not 10,000, and the contract exit target (10,000 people, DM p95 under 1 s, 2,000-person sign-in
  burst under 3 s) is not met.
- What SC-1a fixed: the 2,000-person sign-in burst went from 24.4 s to 2.7 s p95 with the full, correct lists, and
  memory from 3.43 GB to 1.23 GB; the burst into an online organization with `people_since` is 0.88 s at 3,000.
- What bounds it now is relay CPU through the single state lock, not memory: every request of every person passes
  the one hub lock, and at 5,000 people requests queue behind it until clients time out.
- License: `ORG_PEOPLE_MAX` stays 10,000 only pending the owner's decision. It is above what one relay is measured
  to hold (contract Q4 and P23 say the license limit should not exceed it).
- Next architectural step: split the global lock (state sharded per conversation and per session, so a message,
  a poll and a sign-in no longer wait for each other), and make `people_since` versions survive a relay restart.

## Commands

Relay builds (in `native/lucid-relay`):

    cargo build --profile lab --locked --features dev-license --target-dir target/base   # before, 42e8480e9
    cargo build --profile lab --locked --features dev-license                            # after

Load runs (app repo, Hub venv Python, HOME and USERPROFILE set to a temporary folder):

    python tools/relay_load.py --relay-bin <before>/lucid-relay.exe --people 2000 --seconds 60 --procs 8 --rate 0.5
    python tools/relay_load.py --relay-bin <after>/lucid-relay.exe --people 2000 --seconds 60 --procs 8 --rate 0.5
    python tools/relay_load.py --relay-bin <after>/lucid-relay.exe --people 5000 --burst 2000 --seconds 60 --procs 8 --rate 0.05
    python tools/relay_load.py --relay-bin <after>/lucid-relay.exe --people 10000 --burst 2000 --seconds 60 --procs 8 --rate 0.05
    python tools/relay_load.py --relay-bin <after>/lucid-relay.exe --people 2000 --burst 1000 --people-since --seconds 30 --procs 8 --rate 0.05

`--people-since`: the burst people say hello once before the burst (`hello_first`) and send that answer's
`people_version` in the burst. Local smoke (Windows, 19bff679f): burst p95 0.88 s, answers 469 KB mean (the warm
and first hellos ran at the same time, so most people changed after each version), relay 709 MB peak.

For the Linux measurement the same runs take `--remote lucid@10.40.1.99 --remote-bin /home/lucid/<binary>
--ssh-key <key>` instead of `--relay-bin`.
