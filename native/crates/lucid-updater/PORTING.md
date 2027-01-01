# lucid-updater porting notes

The check, the download and the install that `electron-updater` did for `desktop/updater.ts`. The design and
the differences are in `docs/parity/updates.md`.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/updater.ts` | `9ef6684c8dc9ce02818164c494fcbe66c2c8b913` | `9ec6726ba8` |
