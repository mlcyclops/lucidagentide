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
| Organization size one relay holds (`ORG_PEOPLE_MAX`) | 3,000 (owner accepted, contract Q4) | Linux VM 250, 8 vCPU / 8 GB, rounds 2 and 3 below |
| Sessions per relay (`max_connections`) | 20,000 connections | default; refusal tested by unit tests, not under load |
| Replication throughput | not measured | needs two relays |

The license format still parses `users` up to 10,000 (`USERS_FORMAT_MAX` in `license.rs`), so licenses already
issued stay valid; seats are admitted up to min(license `users`, `ORG_PEOPLE_MAX`). A person past it is unseated at
once (`relay-full`, no 14-day clock) and refused with the no-seat words and "This relay already serves as many people
as one relay is measured to hold."; the relay logs `license.people` once at start when the license names more; the
console's License and Seats pages show both numbers with that reason.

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
- Round 2: versions survive a restart. The relay id, the counter and each person's version are saved in
  `ext.people_versions`; a relay started from that state answers a delta for any version the relay before it
  saved (the people who were online then come back as changed, now offline), and the whole lists for a version
  handed out after that relay's last save (a crash). Unit test `people_since_outlives_a_restart`.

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

## Round 2: the hub lock (584b62ddc, 9b458f265; VM 250, generator on the PC, 60 s, 8 generator processes)

What the profile showed (`perf` on the lab build, which now keeps symbols, and the new `lock route=...` lines):

- The lock was held only about 25% of the time at 3,000 people, yet every take waited 0.3 to 0.6 s on average
  (p99 4 to 8 s). Thousands of connection threads parked on one lock: each request took it about five times (the
  government, pausing and revocation checks, the version gate, the route), the presence ticker woke about 2,000 polls
  a second that each took it again, and a save held it 65 to 130 ms every 2 s. The queue drained at the speed of
  thread wake-ups, not of the work done under the lock.
- About a fifth of the relay's CPU copied every event into every poll's answer (`Queued::answer`).

What changed:

- One take per request for the checks before the route (`Hub::precheck`).
- Session mailboxes (meet_fanout.rs): each session's queue, presence cursor and waiting polls have their own lock; the
  presence log has its own read-write lock. An inbox poll never takes the hub lock. Lock order: the hub lock, then
  one mailbox, then the presence log; a poll takes only its mailbox and then the log.
- Poll answers are written as text straight from the shared events (no copy); JSON strings copy plain ASCII runs.
- Saves: state.json is written whole from memory only below 256 KiB (was 4 MiB); a compaction folds state.json and
  its segments from disk without the hub lock (`Hub::fold_journal`).
- `people_since` survives a restart: the relay id, version counter and each person's version (with a hash of the
  entry) are kept in `ext.people_versions`; a restarted relay answers deltas for the versions the relay before it
  saved, and refuses (whole lists) versions handed out after that relay's last save.
- Metrics: `lock route=...` (takes, held share, held and wait percentiles) and `answered route=...` (the relay's own
  request and TLS handshake times) every 10 s in the relay log.

| Run | Build | DM p95 | DM p50 | DM delivery p95 | Requests/s (DM, chat, join, leave, status) | Burst hello p95 | Errors | Undelivered DMs | Relay CPU mean |
|---|---|---|---|---|---|---|---|---|---|
| 2,000, empty org, 0.5/s | d3fb365fa | 4.0 s | | 5.9 s | 747 | 2.7 s | 0 | 278 | 555% |
| 2,000, empty org, 0.5/s | 9b458f265 | 2.1 s | 0.81 s | 3.1 s | 1,077 | 3.1 s | 1 (room full) | 141 | 562% |
| 3,000, 1,000 people_since, 0.1/s | d3fb365fa | 7.0 s | | 11.2 s | 500 | 0.88 s | 4 | 273 | 542% |
| 3,000, same | timing build (075d461ee + counters) | 6.1 s | 1.7 s | 9.4 s | 490 | 0.97 s | 1 | 117 | 556% |
| 3,000, same | 584b62ddc | 2.3 s | 0.14 s | 4.4 s | 675 | 0.86 s | 0 | 1 | 466% |
| 3,000, same | 9b458f265 | 2.8 s | 0.20 s | 5.1 s | 669 | 0.91 s | 2 | 0 | 472% |
| 5,000, 2,000 people_since, 0.05/s | d3fb365fa | 13.9 s | | | 397 | 3.4 s | ~1,800 timeouts, 180 x 410 | 871 | |
| 5,000, same (two runs) | 584b62ddc | 9.6 to 12.2 s | 1.6 to 2.7 s | 15.6 to 18.4 s | 461 to 533 | 3.1 to 3.8 s | 95 timeouts and 32 x 410; 32 timeouts and 660 x 410 | 19 to 454 | 479% |
| 5,000, same | 9b458f265 | 10.3 s | 2.0 s | 13.9 s | 537 | 3.3 s | 0 | 48 | 490% |

The relay's own DM times at 5,000 (`answered route=dm`) fall from p95 10 s in the first 20 s after the sign-in
burst to p95 1.6 s and p50 0.33 s once it settles; at 2,000 they are p50 0.4 to 0.9 s, p95 1.3 to 1.8 s. The
generator ran at 940% to 1,220% CPU on the PC (its own interpreter locks), so the client-side numbers include its
own queueing; it is close to what this generator can drive.

The 10,000-person run was not made: 5,000 still misses the target (DM p95 under 1 s).

What bounds it now:

1. The sign-in burst. 5,000 full hellos (about 1 MB each) in about 15 s hold the hub lock 66% of the time (patching
   the shared people lists, the announcement, the unread counts, about seven takes per hello) and push about 6 GB of
   JSON through TLS; requests queued behind it take 10 s or more for the next 20 s.
2. Saves. `journal_delta` hashes every directory, read and receipt entry under the lock; at 2,000 people after a
   minute of traffic a save holds the lock 130 to 270 ms every 2 s. The next step is to mark changed entries as they
   change (as `Kept` does for conversations) so a save costs what changed.
3. TLS: every request is a new mutual-TLS connection; handshakes (ECDSA verifies of the chain, the CertificateVerify
   and the CRL on every connection) are about half of the relay's CPU. Caching the CRL check per issuer and keeping
   connections open would cut it.

Measured organization size one relay holds on 8 vCPU / 8 GB: 3,000 people at 0.1 actions per second per person with
no errors, no undelivered messages and DM p50 0.2 s (p95 2.3 to 2.8 s); 5,000 people complete without errors but
with DM p95 about 10 s. The contract exit target (10,000 people, DM p95 under 1 s) is not met.

## Round 3 (9965b8269; VM 250, same runs)

What changed:

- Saves: `directory`, `read` and `receipts` are `KeptObj` sections that record which people's entries changed;
  a save hashes those entries only (the other sections and `ext` are still compared whole).
- Hello: TB-1's `trust_seen` runs inside `phone_hello`'s take of the hub lock. Per hello the takes are now the
  precheck, `hello_open` and that one. The rest of the takes seen in the warm phase of these runs is the license
  gate's seat check for a principal the relay has never seen (`MeetGate::check(true)` scans the directory through
  `seat_live` and writes meet-seats.json): it runs once per person in an organization's life, so the load test's
  brand-new organization pays it 5,000 times; a restart burst does not.
- TLS: the client verifier keeps each revocation verdict (not revoked, or revoked) per (issuer, serial) until the
  earliest `nextUpdate` of its CRLs; a new CRL file makes a new verifier. In `perf` at 3,000 people (share of all
  samples): `MeetVerifier::verify_client_cert` 9.2% before, 3.9% after; its revocation step 5.7% before, 0.7% after;
  the whole handshake (`complete_io`) 26.0% before, 20.6% after; machine idle 43% before, 49% after.

| Run | DM p95 (client) | DM p50 (client) | Relay-side DM p95 (`answered route=dm`), settled | Errors | Undelivered | Relay CPU |
|---|---|---|---|---|---|---|
| 3,000, 1,000 people_since, 0.1/s | 3.7 s | 0.08 s | 16 to 57 ms (p50 0.5 to 2 ms); 1.3 to 5.2 s in the 20 s after the burst | 1 | 130 | 431% |
| 5,000, 2,000 people_since, 0.05/s | 11.6 s | 2.6 s | 0.79 s in the last window; 7 to 15 s in the 40 s after the burst | 2 timeouts | 156 | 479% |

The client-side numbers include the generator's own queueing: at 5,000 people the generator on the PC runs at
1,240% CPU on average (1,690% at peak), close to its own limit, and its 8 Python processes wait for their
interpreter locks. The relay's own `answered` times are the better measure of the relay. The 10,000-person run was
not made (5,000 has client-side DM p95 above 2 s).

Remaining limits: (1) the sign-in burst (full hellos of about 1 MB each, and the seat check above for new people)
keeps the relay behind for 20 to 40 s at 5,000; (2) a save still holds the lock 60 to 180 ms (the other sections and
`ext`, including the 5,000 entries of `ext.people_versions`, are compared whole); recording touched `ext` entries the
same way is the next step; (3) TLS handshakes are still about 40% of the relay's CPU.

## Conclusion

- On 8 vCPU and 8 GB, one relay holds about 2,000 to 3,000 people at these stress rates, with degraded latency (DM
  p95 4 to 7 s); not 10,000, and the contract exit target (10,000 people, DM p95 under 1 s, 2,000-person sign-in
  burst under 3 s) is not met.
- What SC-1a fixed: the 2,000-person sign-in burst went from 24.4 s to 2.7 s p95 with the full, correct lists, and
  memory from 3.43 GB to 1.23 GB; the burst into an online organization with `people_since` is 0.88 s at 3,000.
- What bounds it now is relay CPU through the single state lock, not memory: every request of every person passes
  the one hub lock, and at 5,000 people requests queue behind it until clients time out.
- License: `ORG_PEOPLE_MAX` is 3,000, what one relay is measured to hold (contract Q4 and P23, owner accepted); the
  license format's bound stays 10,000 so issued licenses parse, and seats stop at the smaller of the two.
- Round 2 (above) split the polls off the global lock (per-session mailboxes), cut the checks to one take per
  request, took the fold of saves off the lock and made `people_since` survive restarts: 3,000 people now run with
  no errors and DM p50 0.2 s; 5,000 complete without errors but with DM p95 about 10 s. Next: saves that cost what
  changed, a cheaper sign-in burst under the lock, and fewer TLS handshakes per request.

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
