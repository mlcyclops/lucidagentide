<!-- Copyright (c) 2026 TechLead 187 LLC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Meet relay release runbook: patch day, migration and stranded enrollments

Operator steps for a Meeting Hub relay installed from signed release media (`deploy/meet_release.py`, provisioned
as `/usr/local/libexec/lucid-relay-release.py`, with `/etc/lucid-release/trusted.pem` and
`/etc/lucid-release/meet.sha256`). See ADR-0810 (2026-12-21 revision).

## What each step checks

| Step | Signature and approved pin | File digests | Host loader digests (glibc, libm, libgcc, ld) |
| --- | --- | --- | --- |
| `sign` (build host) | writes | writes | records |
| `preflight` | yes | yes | no |
| `stage` (installer) | yes | yes | yes, against this host |
| `activate` (installer, rollback) | yes | yes | no |
| `current --start` (every service start, `ExecStartPre`) | yes | yes | no |
| `current` (installer, after the relay joins) | yes | yes | yes |

The start gate never reads loader bytes, so a host library update cannot stop the relay from starting, including
the restart after a role change.

## Patch day (a host library update)

1. Apply the operating system updates as usual (`apt-get upgrade`, unattended upgrades). The relay keeps starting:
   the start gate checks only the signed files and the approved pin.
2. Optional check, as root: `python3 -I /usr/local/libexec/lucid-relay-release.py current --key
   /etc/lucid-release/trusted.pem --profile <profile> --out /opt/lucid-meet/releases`. After a loader update this
   reports `system loader digest mismatch`. That is expected and changes nothing that runs.
3. Before the next install or upgrade on that host, get release media signed on a build host with the same patched
   loader, and the new approved inventory SHA-256 from independent approval. `stage` refuses media signed for the
   old loader (`system loader digest mismatch`); that refusal is the signal to re-sign, not to bypass the check.
4. Write the new SHA-256 to `/etc/lucid-release/meet.sha256` and run the installer again. A failed start puts the
   previous release link back.

If an install run finds the active release does not verify at all (a tampered or removed file), it says so,
replaces it, and on a failed start puts the old link back as it was.

## Migrating an install from before signed releases

- Linux: a regular file at `/opt/lucid-meet/lucid-relay` is adopted when it is root-owned and writable by no one
  else. The installer keeps a verified copy at `/opt/lucid-meet/legacy/<sha256>/lucid-relay` and prints its
  SHA-256. When that program is the one the console serves, it is staged without a download. If the first signed
  start fails, the installer stops the relay, puts the adopted program and its earlier unit file back, and leaves
  the relay stopped for review. A program that does not qualify is refused: check it and fix its owner or mode.
- Docker: an image recorded as `lucid-relay-local:<version>` is adopted when it is on the host and is the image the
  relay container runs. It is kept, untouched, as the restore point; the new image replaces it in `image` only after
  the relay joins. Any other recorded image is refused.
- The Admin Console's update rerun takes the same path.
- To return to an adopted Linux program by hand: stop the relay, run
  `python3 -I /usr/local/libexec/lucid-relay-release.py restore --key /etc/lucid-release/trusted.pem --profile
  <profile> --out /opt/lucid-meet/releases --legacy <sha256>`, and restore the unit file you backed up. The new unit's
  start gate refuses a program that is not a signed release.

## A protected enrollment stuck in `signing`

The relay records its claim before it asks the certificate server to sign. When the answer is lost (the call failed
after it was sent, the relay stopped during the call, or the answer was not a decision), signing again could issue
a second certificate, so the request waits for an admin. The device gets 503 "needs reconciliation by an admin".

1. Find it: `GET /v1/admin/pending` lists it under `reconcile` (invite serial, person, device, check code,
   `settled`), and the Console shows it on the enrollments page under Needs reconciliation.
2. Wait until `settled` is true (the signer timeout plus 5 s since the call began). Before that the relay refuses.
3. Look the request up in the certificate server's own records by person, device and check code.
4. Resolve it as a relay admin with `POST /v1/admin/enrollment/resolve` and `{"session", "seed_serial", "outcome"}`:
   - `signed` with `cert_pem` and `ca_pem` when the server issued it; the relay checks the certificate's email,
     device and key against the request;
   - `refused` with an optional `reason` when the server refused it or it must not be issued;
   - `waiting` only when the server confirms it issued nothing; the request returns to the approval list.
5. The device then resumes with its private receipt and receives the decision.

A refusal the certificate server returns (an HTTP 4xx answer) never strands a request: a refused admin approval puts
the request back on the approval list, and a device's own request is refused or waits for an admin.
