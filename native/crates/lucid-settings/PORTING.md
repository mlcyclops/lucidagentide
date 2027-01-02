# lucid-settings porting notes

This crate was written from `docs/parity/settings-path.md` and `settings-path-examples.json`. The TypeScript was read
after both roles were done and tested, to compare.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/settings_path.ts` | `6de31c37ca13c3c1281f1560d6220896d2a82b9d` | checked against `3f7548b39` |
| `desktop/settings_store.ts` | `1552297f23ff988745df405a88062f410858781e` | checked against `3f7548b39`: file, secrets, roles |

The setters and getters of `settings_store.ts` (themes, accounts, voices and so on) are not in this crate. They belong
to the modules that use them.

## Where things are

| Part of the document | Rust | Tests |
|---|---|---|
| The two lists, the table of effects, maps, notes | `src/registry.rs` | `tests/protocol.rs` compares each with the document |
| A change, a message, "Equal" | `src/change.rs`, `src/json.rs` | the examples in `tests/protocol.rs`, unit tests |
| The start | `src/role.rs` | unit tests |
| The owner, the file | `src/owner.rs`, `src/file.rs` | `tests/owner.rs` |
| The sender, the reader | `src/sender.rs` | `tests/sender.rs` |
| Secrets | `src/vault_names.rs` | `tests/owner.rs`, `tests/sender.rs` |
| Two processes, two languages | | `tests/two_languages.rs`, `tests/peer.ts` |

`cargo test -p lucid-settings` runs everything that needs no `bun`. With `bun install` done in the repository and in
`desktop/`, `cargo test -p lucid-settings --test two_languages -- --include-ignored` adds the pairs with TypeScript;
CI does that in `.github/workflows/settings-path.yml` on Linux and Windows.

## What the caller brings

- `Clock`, `Transport`, `Vault` and `FollowUp` are traits. The vault of the engine is ported in `lucid-vault`; an
  adapter gives it these two calls. `Vault::write` is one step under the vault's own lock.
- `Owner::handle` takes a parsed request and blocks until the work after the change is done. `not_the_owner` answers in
  a process that is not the owner.
- The token is an argument. The process takes it from the hand-over on standard input.
- `role()` reads the variables. The engine itself removes `NOT_FOR_CHILDREN` from its environment and sets
  `LUCID_SETTINGS_OWNED` for its children.
- Waiting is explicit: `Sender::save` gives back a `Saving`, and the reply to the user waits for it. TypeScript finds
  the changes of a request by itself.

## Behaviour the document leaves open

- JSON is kept exactly. Half of a surrogate pair in the file goes through unchanged, and it equals nothing a message
  can carry. Names that are whole numbers stay where they are in the file.
- A file with a number past a double, or nested deeper than 127, is an error that changes nothing. It is not damaged.
- The owner writes its own changes only through `Owner::update`, which loads, lets the caller change and saves with
  nothing in between. A count is then right, and every secret an entry names is there. In TypeScript a load and a save
  without an `await` have the same effect.
- `Sender::save` uses the settings up: whoever saves again loads again. TypeScript's setters do that too.
- The secrets the file itself still holds move before an own save stores new ones, and the older
  copies beside the file are cleaned after each move.
- A write that stores no new secret reads the vault first and leaves one that cannot be read as it is.
- A save that cannot write the file puts back only the names that still hold what it stored.
- A second try of a message whose work is still running waits for that work. A message with no work after it does not
  wait for the work of another one.
- The work of two messages may run in another order than their writes, so `FollowUp` reads the settings again.
- The work after a change follows only what was written. A change that was in the file already starts none.
- The change to an entry of a setting that is no map in the file is answered with `changed`.
- A message without changes that does not say `credentials` is `invalid`.
- A machine that can keep no vault (`Vault::is_there`) has its secrets in the settings file, as in TypeScript. The
  owner alone puts them there. A sender still needs a usable vault to change a secret, and a vault that is there and
  cannot store saves nothing.
- The bytes of a damaged file are kept before it is repaired. When they cannot be kept, the file stays as it is, the
  settings come from `.bak`, and nothing can be saved until the repair works.
- When `.bak` cannot be written, a line in the log says so and the file is written.
- `workspace` includes `restart`, and `credentials` includes `env`: a message with both runs the larger one.
- After its rename the file's folder is synced too, on Unix.
