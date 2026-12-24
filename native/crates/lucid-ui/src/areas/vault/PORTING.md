# vault area: porting notes

Source (read-only, the specification): `desktop/renderer/vault_settings_view.ts`, `vault_settings.ts`,
`vault_env_view.ts`, `vault_env_panel.ts`, `vault_dest_card.ts`, `vault_dest_ui.ts`, `secret_intake.ts`,
their `*.test.ts`, and the `/api/vault/*` and `/api/secret-requests*` routes in `desktop/dev.ts`.

Rows come from `docs/parity/inventory.md` on `origin/parity/inventory` (PR #921). A row is taken when its
Electron location is one of the files above, or it describes a screen those files draw.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/renderer/secret_intake.ts` | `0853c171da8fce5018eeef981cdef76c95407869` | `a641df40a0` |
| `desktop/renderer/vault_dest_card.ts` | `947a57ac70227a68db035e0b25a84ad3f06ee9b3` | `cbd9656f7e` |
| `desktop/renderer/vault_dest_ui.ts` | `195d99edede3eb152ea51d2d075516c194a0131b` | `cbd9656f7e` |
| `desktop/renderer/vault_env_panel.ts` | `1f60f1137d1dae2dcd579f3f0ee4994f065d3acc` | `588c728e10` |
| `desktop/renderer/vault_env_view.ts` | `e148658f515f19a73b0c4734cc08ed67e89baa13` | `588c728e10` |
| `desktop/renderer/vault_settings.ts` | `148473cacabcf277ad75db8dc04fd85b404fdf92` | `951503efe6` |
| `desktop/renderer/vault_settings_view.ts` | `43edc15e2422b2792498ff013371afda8dea9fe2` | `627e91e08f` |
| `desktop/secret_intake_view.ts` | `859536f417adf009381a1859ab78de99ae06322e` | `a641df40a0` |

## Chain

| PR | Screen | Rows | Count |
|---|---|---|---|
| 1 | Credential vault card: status, list, rotate, remove, backup, restore | SETTINGS-563, 564, 566 to 600, 602 to 612; SHELL-074 | 49 |
| 2 | Import from .env card and the one-time offer | SETTINGS-661, 663 to 680, 683 to 687, 690, 691; APPC-188, APPD-338 | 28 |
| 3 | Vault destinations (Enterprise) card | SETTINGS-620, 622 to 636, 638 to 643, 645 to 658 | 36 |
| 4 | Agent secret request dialog (`request_secret`) | SETTINGS-132 to 143, 146, 148 to 155, 157, 158; APPA-360, APPA-383, APPD-640 | 26 |

Taken: 139 rows. Screen 1 shipped as two PRs (#954 pure layer, #955 card). Inventory ids skip some numbers (SETTINGS-156, 601, 613 and others do not exist).

## Not taken (another owner)

- Settings search keywords (SETTINGS-565, 621, 662) and the Overview tile (SETTINGS-615 to 619): the
  `settings` area owns the search index and the Overview.
- Engine behaviors with no window surface (SETTINGS-144, 145, 147, 614, 637, 644, 659, 660): open engine
  work (ADR-R001 amendment 3). Until then the Rust UI shows what the TypeScript engine reports.
- Vault rows wired from other screens (provider keys, whitelist credentials, git tokens, Meeting Hub,
  Figma): those screens' areas (`providers`, `settings`, `repo_git`, `remote`, `design`).

## Row status

Rows of the chain table are done, with a test in `tests/vault_*.rs`, except:

- Partial: SETTINGS-690, 691 and APPC-188 (offer hook not called by any workspace event yet; Review on an inline banner).
- Partial: SETTINGS-141 (typed key file path, no picker); APPA-383 (dialog only over the vault area until the shell has an overlay slot).
- Left: SETTINGS-142 (browser file input fallback, no browser in a native window); SETTINGS-158 (render-failure fallback, no such failure in egui).

## Quirks kept

Filled in per PR below as each screen lands.

### PR 1: Credential vault card

- Dates render in UTC with en-US month names (`Dec 21, 2026`); the original's
  `toLocaleDateString` follows the OS time zone and locale, so a time near midnight can show the
  neighboring day and a non-English OS shows other month names. A missing or non-positive time shows the
  original's en dash; a time past 8.64e15 ms shows `Invalid Date`, as the original does.
- Remove asks with an inline confirm row under the entry (Cancel, Remove), not a toast: the kit's
  toasts have no action buttons. The texts are the original's.
- Toasts drop their `OK` action button for the same reason; they fade on the original timeouts.
- Back up now saves through `AreaCtx::file_dialog` (`SaveText`, owner-only). Restore picks its file
  with `PickFile` and refuses anything but a regular file (a FIFO would block the read).
- The Settings cards "Credential vault", "Vault destinations (Enterprise)" and "Import from .env"
  draw these cards' bodies (`settings/cards/vault.rs`); the Vault rail area draws them too.
  Each holds its own instance and state: the rail area re-reads its list when it is shown again.
  Replies and dialog results land in `background`, drawn or not, and a card with a call or dialog
  under way survives a Settings reopen.
- A load that failed is retried when the card is expanded again (the original does not retry).
- On Linux without a file-chooser portal or zenity, a file dialog ends in `Failed("no file dialog
  on this system")`, not rfd's cancel.
- Field placeholders show as a label column beside each field: the kit's `text_field` and
  `secret_field` take no hint text.
- A reply that is not a `{ok,data}`/`{ok:false,error}` envelope reads "the engine answered with
  something this build cannot read"; the original names the HTTP status, which an `Engine` reply
  does not carry. `EngineError::Failed(why)` shows `why`; `NotStarted` shows the original's "the
  engine could not be reached".
- Replies are parsed with `lucid_base::json::from_slice`, which reads a lone surrogate escape (a
  `last4` that splits an emoji) as U+FFFD. `last4` is shown without it (the UI fonts have no
  glyph for it), where the original shows a replacement mark. A number beyond f64 such as `1e400`
  is still refused: such a list reads as unreadable (fail-closed).
- An empty `last4` is treated as absent, matching the original's truthy check.
- No icons on buttons or notes (the original draws shield, refresh, close, download glyphs).
- Restore clears its passphrase when the request is sent, not when the reply lands; same end state.
- Back up now clears both passphrase fields (and the meter) only after the file is saved, as the
  original does; a refusal, write error or cancel keeps them.

### PR 2: Import from .env card

- Review and Not now for the one-time offer sit on an inline banner under the card header (title,
  text, two buttons); the original puts them on the toast, and the kit's toasts have no actions. The
  toast keeps the original's info tone, text and 15 s timeout. Review opens the card and runs the
  scan; it does not open Settings or scroll, the banner is already inside Settings.
  `VaultArea::offer_env_import` is the hook; nothing calls it until the workspace area raises a
  "workspace opened" event (SETTINGS-690, 691 and APPC-188 partial).
- The once-per-workspace memory lasts for this run only. The original also keeps
  `lucid.vaultEnvOffered` in localStorage (last 200 workspaces); the Rust UI has no store for it yet.
- "until {time}" in the "Secrets written to the file" toast is UTC, en-US `h:mm:ss AM/PM`; the
  original's `toLocaleTimeString` follows the OS time zone and locale.
- Each button is disabled until its own reply lands. Import stops being busy when the import reply
  lands; the rescan then disables only Scan (the original keeps Import disabled through the rescan).
- A reply that is not an envelope, or a scan or import reply of the wrong shape, reads "the engine
  answered with something this build cannot read"; the original names the HTTP status or renders the
  bad data. An unreachable engine reads the panel's own "the engine did not answer".
- The duration dropdown's accessible name is "Duration"; the original select has no label.
- Every rescan resets the blank and `.gitignore` boxes and re-ticks the default rows, as the
  original's re-render does. The "Write .env temporarily" block stays as the user left it.
- No icons on buttons or notes.
- Golden fixtures compare the original's markup as visible text runs plus which boxes are ticked,
  disabled or "Replace my saved ..." boxes. The offer, write and blank toast texts live in
  `vault_env_panel.ts`, not the pure module, so `tests/vault_env.rs` checks them instead.

### PR 3: Vault destinations (Enterprise) card

- Dates (`added ...`, `Last auto-backup ...`) render as `toLocaleString` medium/short in UTC with
  en-US names (`Nov 1, 2026, 1:05 PM`); the original follows the OS time zone and locale. A missing,
  non-finite or out-of-range time shows `Invalid Date`, as the original does.
- Push all now and remove ask with an inline confirm row under the destination (title, body, Cancel,
  then Push or Remove), not a toast with actions: the kit's toasts have none. Esc closes the row.
- The Cloud and Auth selects are egui combo boxes with a one-line label column ("Cloud", "Sign-in");
  the client-secret picker is labeled "Client secret (vault entry)". The original's selects have no
  label. Other fields show their placeholder as a label column, as in PR 1.
- For non-Azure kinds the summary lists config fields in key order (`serde_json` maps are sorted;
  the original keeps insertion order). Only azure-kv exists in the add-on today.
- Any refresh after Save, Remove or auto-backup resets the form to Add (collapsed) and clears result
  notes and busy labels, as the original's whole-section re-render does.
- Toggling auto-backup shows the new state at once and disables the checkbox until the engine
  replies, then the card refreshes; a failure toasts "Auto-backup not changed".
- A non-envelope reply reads "the engine answered with something this build cannot read";
  `NotStarted` reads "the engine could not be reached".
- No icons; the remove button is a cross icon button named "Remove this destination". The form
  header reads "+ {title}" and is an expandable button.

### PR 4: Agent secret request dialog

- The pending list is polled every 3 s while a turn runs or a dialog is open, and every 15 s else. The Rust UI has no event stream,
  so the poll stands in for `secret-request` events and stream reattach (APPA-360, SETTINGS-157). A
  failed poll reads as an empty list, as the bridge's `secretPending` does, so an open dialog closes
  with "Secret request ended".
- A queued request opens only after a fresh pending list confirms it, as `showNext` does. Requests
  already shown and closed in this window are never reopened.
- "Choose a key file" shows a "Key file path" field and a "Read key file" button; the engine reads
  the path (absolute, a regular file, at most 64 KB). No native picker (SETTINGS-141 partial) and no
  browser `<input type=file>` path (SETTINGS-142 left: a native window has no browser fallback).
- No fallback for a dialog that fails to render (SETTINGS-158 left: an egui Modal has no render
  failure to fall back from).
- The shell draws only the active area, so the dialog appears only while the vault area is drawn
  (APPA-383 partial). It needs an always-drawn overlay slot in the shell (contract candidate).
- Cancel and Esc close at once, without waiting for the cancel reply. Clicking the backdrop does
  nothing, as in the original.
- Selects show their label to the right (egui `ComboBox::from_label`). The "Name" placeholder "e.g.
  Production vault" is not shown: the kit's `text_field` takes no hint text.
- Store errors that come back as `EngineError::Failed(why)` show `why` with code `refused`.
  `NotStarted` and an unreadable body show "the LUCID engine could not be reached".
- The eye is painted (the kit fonts have no eye glyph) and reports its pressed state through
  accesskit `selected`. A PEM or JSON value is masked as one row of dots.
- Text the original builds inline in `openDialog` (stored line, error lines, wait text, the replace
  error) is copied verbatim and covered by unit and UI tests, not golden cases.
- On Linux and Windows the editor name comes from compile-time `cfg` flags, not a user agent. The
  original's "Close the your text editor tab" wording is kept.
- The typed value is wiped when the request is sent and when the dialog closes (also on drop), and
  the field's undo history is dropped on close. The serialized request body (the `json!` value and
  its `String`) is not zeroized, same as PR 1's rotate body.
- Esc with a select open closes the select, not the dialog.
