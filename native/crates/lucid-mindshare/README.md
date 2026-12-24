# lucid-mindshare

Lucid Mind Share v0, internal and owner only. A command-line tool that keeps the LUCID personal knowledge graph
(the "mind") in sync between your own machines through a folder that a sync client copies around (OneDrive by
default), merges two minds that have diverged, and lists the machines in the Mind Share.

- It reads and writes `~/.omp/lucid-personal.kg.enc` byte-compatibly with `harness/personal/store.ts`, unlocking
  it through the password protector (`lucid-personal.kg.protectors.json`) or, without a protector file, the
  store's own passphrase envelope. It never writes the protector file.
- CUI never syncs: the CUI store (`lucid-cui.kg.enc`) is never opened, and no `cui` fact is exported or imported.
- A recovery code (32 random bytes, shown once) is the root of trust. From it come the root signing key (device
  certificates, revocations) and the mind key (segment encryption). Every machine signs its own segments with its
  own key. The code itself is never stored on a machine.
- The folder is untrusted and write-once: each machine appends signed, encrypted segments to its own
  `journal/<device>/`. Readers check the name hash, the signature and the chain before they decrypt. A gap or
  fork holds that machine at its last good segment with a warning. Sync-client conflict copies and temporary
  files are ignored.
- Facts are matched across machines by content (entity name and kind, normalized statement, scope). Last writer
  wins per fact, and a tie goes to "forgotten", so a forgotten fact stays forgotten.

## Commands

```
lucid-mindshare init --name <name> [--folder <dir>] [--kind laptop|desktop|headless] [--code-out <file>]
lucid-mindshare join --name <name> [--folder <dir>] [--kind laptop|desktop|headless]
lucid-mindshare sync [--dry-run] [--force]
lucid-mindshare devices [--json] [--html <file>]
lucid-mindshare status
lucid-mindshare revoke <device id | name>
```

- `init` starts a Mind Share on the first machine, prints the recovery code once (or writes it to `--code-out`,
  owner-only, never overwriting), and exports this machine's facts. Write the code down: it adds machines and
  restores your mind on a new machine.
- `join` adds another machine. It needs the recovery code and refuses a folder that has no Mind Share for it.
- `sync` exports what changed, reads the other machines' journals and merges them:
  `+N facts, ~M forgotten, +K links from <machines>`. `--dry-run` writes nothing and lists each fact it would add.
- `devices` lists the machines (name, kind, OS/arch, device id, enrolled, last sync, segments, facts exported,
  status: active, revoked or chain-held). `--html` writes a self-contained dark page. It works without the
  knowledge graph passphrase.
- `status` shows this machine, the folder, the user fingerprint, the last sync and whether LUCID is running. The
  pending export count needs the passphrase (`LUCID_KG_PASSPHRASE`).
- `revoke` (needs the recovery code) stops applying a machine's segments after its newest valid one.
- To restore on a new machine: turn on personalization in LUCID there, then `join` and `sync`.

The passphrase comes from `LUCID_KG_PASSPHRASE`, else a no-echo prompt. The recovery code comes from
`LUCID_MINDSHARE_CODE`, else a no-echo prompt. `LUCID_MINDSHARE_HOME` replaces `~/.omp`. The default folder is
`~/Library/CloudStorage/OneDrive-Personal/LucidMindShare` on macOS and `%OneDriveConsumer%\LucidMindShare` (or
`%OneDrive%\LucidMindShare`) on Windows.

## Quit LUCID before `sync`

The LUCID app keeps the knowledge graph in memory and overwrites the file on its next save, so a merge written
while it runs would be lost. `sync` refuses to write the store while LUCID runs and says
"Quit LUCID, then run `lucid-mindshare sync` again to merge N facts." `--force` skips that check. Exporting and
reading are fine while LUCID runs. Before every write the current store is copied to
`~/.omp/mindshare/backups/` (the newest 20 are kept), and the write is atomic.

## v0 limits

- One content key for all time. Revoking a machine stops its new writes from being applied, but it does not cut
  its read access if it still reaches the folder.
- No live sync: run `sync` by hand.
- No relay route yet: the folder is the only transport.
- No capabilities or settings sync: only the knowledge graph's facts and links.
- No UI inside LUCID yet: the HTML machines page (`devices --html`) is the view.

## Tests

```
cargo test -p lucid-mindshare
LUCID_MINDSHARE_TS_E2E=1 cargo test -p lucid-mindshare --test ts_e2e
```

The second runs two stores made by the real `store.ts` through the binary and reopens them with the TypeScript
code. It needs Bun and the worktree's `node_modules`.
