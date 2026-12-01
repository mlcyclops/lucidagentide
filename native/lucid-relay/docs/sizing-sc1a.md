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

## Commands

Relay builds (in `native/lucid-relay`):

    cargo build --profile lab --locked --features dev-license --target-dir target/base   # before, 42e8480e9
    cargo build --profile lab --locked --features dev-license                            # after

Load runs (app repo, Hub venv Python, HOME and USERPROFILE set to a temporary folder):

    python tools/relay_load.py --relay-bin <before>/lucid-relay.exe --people 2000 --seconds 60 --procs 8 --rate 0.5
    python tools/relay_load.py --relay-bin <after>/lucid-relay.exe --people 2000 --seconds 60 --procs 8 --rate 0.5
    python tools/relay_load.py --relay-bin <after>/lucid-relay.exe --people 5000 --burst 2000 --seconds 60 --procs 8 --rate 0.05
    python tools/relay_load.py --relay-bin <after>/lucid-relay.exe --people 10000 --burst 2000 --seconds 60 --procs 8 --rate 0.05

For the Linux measurement the same runs take `--remote lucid@10.40.1.99 --remote-bin /home/lucid/<binary>
--ssh-key <key>` instead of `--relay-bin`.
