# The settings path: one writer for `lucid-gui.json`

While the TypeScript engine and the Rust engine run side by side, one program writes the settings file: the **owner**. The others read the file themselves and send the owner what they want changed. This page is the protocol, and both languages are built from it. TypeScript: `desktop/settings_path.ts` (messages, queue, the lists of settings) and `desktop/settings_store.ts` (file, vault). It is off unless the variables below are set; then every process reads and writes the file as before.

`docs/parity/settings-path-examples.json` holds messages with the expected answer and the file before and after. Both languages run them.

## Parts

| Part | Set by | Reads | Writes |
|---|---|---|---|
| owner | `LUCID_SETTINGS_ROLE=owner`, the token | repairs a damaged file, moves old keys into the vault | the file and `.bak` |
| sender | `LUCID_SETTINGS_ROLE=sender`, the token, `LUCID_SETTINGS_OWNER_URL`, optional `LUCID_SETTINGS_OWNER_HOST` | as it is, with some of its open changes on top | the vault; never the file |
| reader | `LUCID_SETTINGS_OWNED` naming the settings file | as it is | nothing; a save is an error |

**The address.** `LUCID_SETTINGS_OWNER_URL` is the whole address of the route: `http`, a loopback address in numbers (`127.0.0.0/8` or `[::1]`), a port, a path. A name, another scheme, a user, a query or a fragment is refused. The address has to stay the same when the owner restarts. `LUCID_SETTINGS_OWNER_HOST` is the Host header, for an owner that listens on a private port and gives out a public one. The request goes there directly, through no proxy.

**The token** comes in the engine's start line, as `settingsToken` ([engine-start-line.md](engine-start-line.md)). A Rust engine never takes it from the environment. A TypeScript engine with a start line does the same: it only reads the settings until it has the line, and then takes its part. One that is started without a line reads `LUCID_SETTINGS_TOKEN`.

**Behind `lucid-engine-rs`** the group `settings` of `engine-owners.json` says who is what. The token is the app's from its line, or one made for the run.

- **Rust owns it** (the table as it is). `lucid-engine-rs` is the owner and starts the TypeScript engine as a sender, with its own public port as the address. It takes the file over before it starts that engine: it copies the one of an older LUCID when there is none yet, repairs it, moves plain keys into the vault. The public port answers `/internal/settings/change` then, with the token of the settings path; every other path under `/internal/` stays refused. `lucid-engine-rs` does not do the work of the tables below after a change from its sender: that is the engine whose own route made the change, and the route does it. A route of the group in Rust asks the engine for a restart or for the keys again ([internal-calls.md](internal-calls.md)).
- **TypeScript owns it** (an owners file says so). `lucid-engine-rs` is a sender. The message goes over the engine's socket file, only to the engine that `lucid-engine-rs` started and that has proven itself. While no such engine is up nothing is sent, and the public port refuses the path.

Either way another group of `lucid-engine-rs` changes a setting through `native/crates/lucid-engine/src/settings_link.rs` and goes on once the change is on disk. Both engines write the vault, under its locks. Each pushes the secrets it stored itself to the destinations with automatic backup, so the Settings view knows only of the pushes of the group's owner.

**The start.** Whoever starts an engine sets its part each time. An unknown role, a missing token or an address that is not allowed stops the process with a message. An engine removes the role, the address and the host from its environment and leaves its children `LUCID_SETTINGS_OWNED`, an absolute path. A process is a reader when that path and its own settings file are the same file: compare them with links and relative parts resolved, and without letter case on Windows and macOS. A process with another settings file is not concerned. Electron's main process only reads settings, so it gets `LUCID_SETTINGS_OWNED`. The owner starts first.

## The settings

There are two kinds, and one list of each. **A setting that is on neither list is a security setting.**

- A **security setting** has its new value, in every part of the sender, only once the owner has confirmed it. Until then the sender shows the value in the file. This holds in both directions, for switching a lock on as well as off.
- An **ordinary setting** shows the sender's own change at once, before the owner has answered.

Code that acts on a security setting (restarts an agent, writes a security event, calls a provider, answers with the new value) waits for the confirmation first. In TypeScript that is `await settingsSaved()` between the save and the action. Two changes to the same security setting need the same wait between them. A request that changes something and arrives while a security setting is open waits until that one is decided.

When a change from outside is written, the owner does what its own routes do after the same change, and only then answers. The words in the table:

| Word | The owner |
|---|---|
| `env` | reads its environment from the settings again: `keys` (names `mayHoldGlobalEnv` allows, and names it has set itself), `ASKSAGE_BASE_URL`, `ASKSAGE_DATASETS`, `ASKSAGE_QUERY_MODEL`, `ASKSAGE_PERSONA`. What it had set and what is gone is removed |
| `credentials` | does `env`, then sets the variables that come from the vault (`applyVaultEnv()`: `LUCID_EMBEDDINGS_KEY`, `LUCID_LP_<ID>_KEY`, `LUCID_CREATOR_TARGET_<REF>`, the git and Figma tokens) and writes `models.yml` |
| `restart` | restarts its main agent |
| `workspace` | restarts its main agent in the new folder and tells the guests of a shared session |
| `developer` | starts or stops the network watch of the Logs panel |
| `archive` | plans the automatic archive again |
| `fleet` | off: switches automatic approval off in every lane. On: only for new lanes |
| `headroom` | starts or stops the compression proxy |
| `personal` | locks the store that is no longer in use |
| `wake` | registers or removes the operating system's tasks for scheduled jobs |

Order: `credentials` or `env` first, `restart` and `workspace` last, each at most once per message.

### Security settings

| Setting | The owner then |
|---|---|
| `accounts` | |
| `activeAccount` | `restart` |
| `activeVoiceEndpointId` | |
| `asksageBaseUrl` | `env`, `restart` |
| `asksageDatasets` | `env`, `restart` |
| `asksageOnly` | `restart` |
| `asksagePersona` | `env`, `restart` |
| `asksageQueryModel` | `env`, `restart` |
| `attributionMode` | |
| `checkerModel` | |
| `chinaModelsAcknowledged` | |
| `chosenModel` | |
| `chosenModelSource` | |
| `codeGraphAgent` | `restart` |
| `collabIceUrls` | |
| `collabPreferDirectP2P` | |
| `collabPublicRelayOptIn` | |
| `collabRelayUrl` | |
| `collabTurnCredentialRef` | |
| `collabTurnUsername` | |
| `creatorEndpoints` | `credentials` |
| `creatorTargets` | `credentials` |
| `developerMode` | `developer`, `restart` |
| `dotsTtsModel` | |
| `dotsTtsUrl` | |
| `email` | |
| `embeddings` | `credentials` |
| `fleetAutoApprove` | `fleet` |
| `fleetAutoRiskAcceptedAt` | |
| `govconCui` | |
| `headroomEnabled` | `headroom` |
| `jobsExternalWake` | `wake` |
| `judgmentProvider` | `restart` |
| `localProviders` | `credentials` |
| `mcpServers` | `restart` |
| `perCallModel` | `restart` |
| `personalAiExtract` | |
| `personalScope` | `personal` |
| `personalizationEnabled` | `personal` |
| `rateLimitProbe` | |
| `reportRepos` | |
| `resultWindow` | |
| `sandboxWindowsMode` | `restart` |
| `sessionArchive` | `archive` |
| `sessionModes` | |
| `sttProvider` | |
| `sttUrl` | |
| `thirdPartyProvidersAcknowledged` | |
| `ttsAutoSpeak` | |
| `ttsConversation` | |
| `ttsDigest` | |
| `ttsProvider` | |
| `vaultDestinations` | |
| `voiceEndpoints` | |
| `workspace` | `workspace` |
| anything on neither list | `credentials`, `restart` |

An empty cell means that the owner reads the setting each time it needs it, or that the next start of an agent takes it.

### Ordinary settings

`asksageLimit`, `judgeFailures`, `lastModel`, `modelsSeen`, `oauthMemory`, `recentWorkspaces`, `theme`, `tourSeen`, `ttsReadAloudChosen`, `ttsVoice`, `ttsVoiceFavorites`, `ttsVoices`, `uiPrefs`, `userRole`, `username`, `whatsNewSeen`, `workspaceSetupAsked`, `worldUpdatesAnnounced`

After a change to one of these the owner does nothing more.

## A change

A change is one setting: `{"path": [...], "from": old, "to": new}`. Without `from` the setting was not in the file, without `to` it is to be removed. `null` is a value. Settings this version does not know are never touched.

- A path has one element, the top-level key. The value changes as a whole. Fields that belong together, such as an endpoint and its key reference, therefore never come from two sides.
- These keys are maps, and each entry is a setting of its own, with a path of two elements: `accounts`, `activeAccount`, `judgeFailures`, `sessionModes`, `ttsVoices`, `uiPrefs`, `workspaceSetupAsked`. The owner creates a missing map. A map that is removed as a whole, or set to `{}` from nothing, is one change with a path of one element.
- The owner puts a changed entry at the end of its map. The order of `sessionModes` is its age, and the oldest entries go first when it is full. An entry that only moves to the end is a change with the same `from` and `to`.
- An empty string and `__proto__` are not path elements.

**Equal** means equal as JSON. The order of keys in an object does not count. Numbers are compared as IEEE 754 doubles, so `1`, `1.0` and `1e0` are the same, and so are `0` and `-0`. An integer above 2^53 is rounded before it is compared. When a key appears twice in an object the last one counts.

**Order of keys.** The owner keeps the order of keys in the file. JavaScript puts names that are whole numbers first, whatever the order of writing; a Rust owner does not have to copy that.

**Text.** A message with half of a surrogate pair in it (`"\ud800"`) is `invalid`. A file that contains one is not damaged; a program that cannot represent it must not repair the file for that reason.

## The message

`POST /internal/settings/change`, `content-type: application/json`, header `x-lucid-internal: <token>`. The user interface's token and the agents' token do not open it.

```json
{"v": 1, "id": "one per message", "expires": 1766500000000,
 "changes": [{"path": ["uiPrefs", "lucid.zoom"], "from": "1", "to": "1.1"}],
 "credentials": true}
```

`changes` is what one save changed: all of it is applied, or none. `expires` is a whole number of milliseconds since 1970; both programs run on one machine. `credentials` (optional, only `true` counts) says that keys in the vault changed; `changes` may then be empty.

Limits: `v` is 1. `id` has 1 to 64 characters. The body has at most 4 MiB. Two changes in one message may not name the same setting, nor a map and one of its entries. Fields this page does not name are ignored.

The owner checks in this order and answers with the first that applies:

1. Host and Origin, as on every route: 403.
2. The process is not the owner: 404.
3. The token, compared in constant time: 403.
4. The method: 405.
5. The message: 400 `invalid`.
6. An id it has decided: the same answer again, also after `expires`.
7. `expires` is over: 410 `expired`.
8. A change carries a secret: 400 `invalid`.
9. The comparison with the file, below.

It compares each change with the file and writes in one step, with nothing else in between. **Directly before the rename that puts the new file in place it looks at `expires` again**, and before each further try of that rename; when the time is over it writes nothing and answers `expired`. Whatever takes long (a lock of the vault, a slow disk) comes before that look.

| In the file | Status, `result` | Sender |
|---|---|---|
| The new value | 200 `done` | finished |
| The old value | writes, then 200 `done` after the file is on disk | finished |
| Something else, in any of the changes | 409 `changed`, writes nothing | shows the current value and reports that it was changed elsewhere |
| A change to an entry, and the setting is there but is no map (a list, a text, `null`) | 409 `changed`, writes nothing | the same |
| The message has expired | 410 `expired`, writes nothing | as no answer; the owner has not written |
| The message is no message, or carries a secret | 400 `invalid` | reports it |
| The file cannot be read or written | 500 `failed`, nothing is written | tries again |
| Wrong token | 403 | as no answer |

The answer is `{"v": 1, "result": "...", "error": "..."}`. Anything else, such as an answer without a JSON body, counts as no answer. The owner remembers the last 256 decided ids. `done`, `changed` and `invalid` for a secret are decisions; `expired` and `failed` are not. An error after the rename (removing an unused secret, a restart that fails) goes into the log and does not change the answer.

## The sender

**What a save sends.** The difference between the object and what it was loaded from, not between the object and the file. An object that was not loaded has nothing to compare with, so saving one is an error in the owner and in the sender. Code that wants to put back what it changed uses `undoSettings(before, after)`: it sets back only the settings that differ between the two, and only where the file still holds the value of `after`.

**Order.** One message at a time; the next one goes out when the previous one is decided. A change that builds on a refused one is refused too.

**A change the user waits for** is tried for 5 seconds with the same id, every 100 ms, counted from the save or from the owner's last answer, whichever is later. Each try listens until one second after that time. A second try while the owner still works on the first gets the answer of the first.

**Clocks.** The sender measures those 5 seconds with a clock that only runs forward (`performance.now()`, `Instant`). For each try it writes the time that is left, added to the wall clock, into `expires`. The owner compares `expires` with the wall clock. Setting the clock of the machine therefore neither ends nor prolongs the wait.

**When no answer came** the file decides: if it holds every new value, the change is saved. Otherwise the sender drops it, and the text depends on what the sender knows:

- The owner could not be reached, or its last answer was `expired` or `failed`: the change is not saved, and the text says so.
- A message went out and was not answered: "LUCID could not confirm that the setting was saved. Check the current value."

**A note** is what the engine writes down for itself: `judgeFailures`, `lastModel`, `modelsSeen`, `oauthMemory`. Notes have a queue of their own, one change per message, and are tried once a second until the owner answers, each try with the same id and a new `expires` (5 seconds). `expired` means try again. While one waits, only its newest value counts. A refused note is dropped with a line in the log, with one exception: `judgeFailures` counts. When the owner answers `changed` for one of its entries, the sender reads the file, adds its own number of new failures to the value there and sends that as a new message. Notes that are still open when the process ends are lost.

**Credentials.** After a change to `keys` the sender sends a note with `credentials`. One that is still waiting stands for all of them. The request waits for it at most 5 seconds, so that the next message to an agent uses the new key, and never fails because of it.

**The answer to the user.** A request handler runs as before. Before its reply goes out, the server waits for the changes the handler made. If one was not saved, the reply is `{"ok": false, "error": "..."}` with status 200 instead. A handler that waits itself gets an error of its own type (`SettingsNotSaved`), and the server passes its text on. A change made after the reply (in a stream, or in work that goes on) belongs to no request any more: when it fails, a line in the log says so.

**The environment.** A sender puts a confirmed AskSage setting into its own environment after the confirmation (`env` above), not before.

## Secrets

`keys`, `accounts.*[].key`, `mcpServers[].token` and `collabTurnCredential` are never in a message, neither old nor new. They are in the engine's vault: folder `lucid-engine-vault` beside the settings file, or `LUCID_ENGINE_VAULT_DIR`, the format and the lock for several processes as in `engine_vault.ts`.

| Secret | Name in the vault | Named by |
|---|---|---|
| `keys.<ENV>` | `key:<ENV>` | the name itself |
| `accounts.*[].key` | `account:<id>` | `keyRef` in the entry |
| `mcpServers[].token` | `mcp:<id>` | `tokenRef` in the entry |
| `collabTurnCredential` | `turn:credential` | `collabTurnCredentialRef` |

- **Each save gets a new name.** An owner or a sender that saves a new account key, MCP token or TURN credential stores it as `<name in the table>@<8 hex digits>` and puts that name into the entry. An entry and its secret therefore change together, in one rename.
- An entry without the field uses the name in the table; files from before look like this. An empty string says that the entry has no secret. A name that does not begin with the entry's own name and `@` counts as empty. A named secret that is not in the vault is missing; there is no second place to look.
- **A secret belongs to the address it was saved with.** An MCP server whose `url` changes, and settings that get a new `turn:` or `turns:` address in `collabIceUrls`, keep a secret only when another one is saved in the same step. Otherwise the name becomes the empty string, also when the vault cannot be read at that moment. An address is compared as it is written, the whole text: another port, path, letter case or a `/` at the end is another address, and the secret has to be entered again. An address that is no text (an object, a list in a list) counts as one of its own. The owner holds a sender to the same rule: a message that gives an entry a new address and leaves the name of its secret as it was is saved with the empty name. In TypeScript `upsertMcpServer` without a token always writes the empty name, and a local provider's own key (`lpkey_<id>`) is removed from the vault when the provider is removed or saved without that name.
- **After the confirmation** the owner removes what the change no longer uses. The new file is on disk by then.
- **After a refusal** the sender removes the secret it had stored for that save. When it does not know whether the change was saved, it looks at the file ten seconds later and removes the secret only if no entry names it.
- `keys` have no entry that could disagree with them. A new key is valid as soon as it is in the vault.
- A secret the file itself still holds in plain text wins over the vault. When the owner writes an entry whose secret is in the file, the secret stays with it. A sender cannot change a key the file still holds; the owner moves it into the vault first.
- Without a usable vault a save that changes a secret is an error in the sender, and nothing is changed. The owner writes secrets into the file only on a machine with no key store at all; where one refuses or is silent, such a save is an error for the owner too. A vault that cannot be decrypted is left alone while no secret changes.

## The owner's own saves

An object may be older than the last change from outside. The owner therefore also writes only the difference: it loads the file again and puts its changes on top, without comparing old values. Work that reads something, waits and writes (a folder change and the list of scheduled jobs) reads after the wait.

Several owners, or several LUCIDs without one, can use the same file. Each change, a repair and the move of secrets into the vault are made under the group lock `settings-file` ([common-lock.md](common-lock.md)): lock, read, change, secrets into the vault, write, let go. Who does not get the lock within 5 seconds saves nothing and says so; it asks nobody while it holds the lock. Two TypeScript engines that change the same list, such as the MCP servers, in the same moment can still end with the list of the later one, because a list is one setting.

## The file

- Path: `LUCID_GUI_SETTINGS_FILE`, else `~/.omp/lucid-gui.json`. A missing file is an empty profile.
- JSON with two spaces of indentation, no line break at the end, UTF-8, mode 0600.
- Writing: a file `<path>.<pid>.<8 hex digits>.tmp` beside it, fsync, rename. On Windows a rename or an open that fails with `EPERM`, `EBUSY` or `EACCES` is tried up to ten times, 15 ms apart.
- `<path>.bak` is the generation before. It is written before the file, in the same way. A damaged file never replaces it. Once the vault holds the secrets, it is written without them.
- **Damaged** means: not a JSON object. The owner keeps the bytes as `<path>.corrupt-<milliseconds>`, restores `.bak` if that is a JSON object, and first makes sure that nobody replaced the file in the meantime. It repairs first and then compares, so a change built on the damaged state is refused rather than guessed.
- A sender or a reader uses the last copy it has read, else `.bak`. **If there is neither, it does not start**, and says that the file is damaged and that the owner has to repair it first.
- **A file that exists and cannot be read** (a permission, a lock, an I/O error) is an error in every part. It is not an empty profile and not a damaged file.
- A reader must not trust size and time alone: two writes in one clock tick can leave both unchanged. The TypeScript side reads a file again until it is 100 ms old.

## Tests

`native/crates/lucid-engine/src/settings/differential.rs` asks the Rust routes of the group and the TypeScript functions behind the same routes the same things, and compares the answers, the files and the vault.

`native/crates/lucid-engine/tests/settings_link.rs` covers both ways behind `lucid-engine-rs` and the link; its ignored tests use the real engine, change one file from both sides, change the owner and end the engine in the middle of a change, and `settings-path.yml` runs them on Linux.

`desktop/settings_path.test.ts` runs the examples, checks the two lists above against the code, and covers the sender, the secrets and the file. Two processes make 1,000 changes each and none is lost. The owner is killed again and again while 1,000 changes come in, and once for good. `desktop/settings_path_engine.test.ts` runs the real engine in both parts. CI: `.github/workflows/settings-path.yml`, on Linux and Windows.
