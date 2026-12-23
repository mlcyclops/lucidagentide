# The settings path: one writer for `lucid-gui.json`

While the TypeScript engine and the Rust engine run side by side, one program writes the settings file: the **owner**. The others read the file themselves and send the owner what they want changed. This page is the protocol. TypeScript: `desktop/settings_path.ts` (messages, queue) and `desktop/settings_store.ts` (file, vault). It is off unless the variables below are set; then every process reads and writes the file as before.

## Parts

| Part | Set by | Reads | Writes |
|---|---|---|---|
| owner | `LUCID_SETTINGS_ROLE=owner`, `LUCID_SETTINGS_TOKEN` | repairs a damaged file, moves old keys into the vault | the file and `.bak`, by temp file, fsync and rename |
| sender | `LUCID_SETTINGS_ROLE=sender`, `LUCID_SETTINGS_TOKEN`, `LUCID_SETTINGS_OWNER_URL`, optional `LUCID_SETTINGS_OWNER_HOST` | as it is, with its own open changes on top | the vault; never the file |
| reader | `LUCID_SETTINGS_OWNED` equal to the path of the settings file | as it is | nothing; a save is an error |

`LUCID_SETTINGS_OWNER_URL` is the whole address of the route. It has to stay the same when the owner restarts. `LUCID_SETTINGS_OWNER_HOST` is the Host header, for an owner that listens on a private port and gives out a public one.

An engine removes the first four variables from its environment when it starts and leaves its children `LUCID_SETTINGS_OWNED`. Whoever starts an engine sets its part each time. Electron's main process only reads settings, so it gets `LUCID_SETTINGS_OWNED`.

## A change

A change is one setting: `{"path": [...], "from": old, "to": new}`. Without `from` the setting was not in the file, without `to` it is to be removed. `null` is a value. Settings this version does not know are never touched.

- A path has one element, the top-level key. The value changes as a whole. Fields that belong together, such as an endpoint and its key reference, therefore never come from two sides.
- These keys are maps, and each entry is a setting of its own, with a path of two elements: `accounts`, `activeAccount`, `judgeFailures`, `sessionModes`, `ttsVoices`, `uiPrefs`, `workspaceSetupAsked`. The owner creates a missing map. It puts a changed entry at the end of the map, because the order of `sessionModes` is its age; a Rust owner has to keep the order of keys. A map that is removed as a whole, or set to `{}` from nothing, is one change with a path of one element.
- Two values are equal when they are equal as JSON; the order of keys in an object does not count.
- `__proto__` is not a path element.

## The message

`POST /internal/settings/change`, `content-type: application/json`, header `x-lucid-internal: <token>`. The user interface's token and the agents' token do not open it.

```json
{"v": 1, "id": "one per message", "expires": 1766500000000,
 "changes": [{"path": ["uiPrefs", "lucid.zoom"], "from": "1", "to": "1.1"}],
 "credentials": true}
```

`changes` is what one save changed: all of it is applied, or none. `expires` is a time in milliseconds since 1970; both programs run on one machine. `credentials` (optional) says that keys in the vault changed; `changes` may then be empty.

The owner compares each change with the file and writes in one step, with nothing else in between:

| In the file | Status, `result` | Sender |
|---|---|---|
| The new value | 200 `done` | finished |
| The old value | writes, then 200 `done` after the file is on disk | finished |
| Something else, in any of the changes | 409 `changed`, writes nothing | shows the current value and reports that it was changed elsewhere |
| The message has expired | 410 `expired`, writes nothing | as no answer |
| The message is no message, or carries a secret | 400 `invalid` | reports it |
| The file cannot be read or written | 500 `failed` | tries again |
| Wrong token | 403 | tries again |

The answer is `{"v": 1, "result": "...", "error": "..."}`. The owner remembers the last 256 decided ids and gives the same answer to a repeated one, also after `expires`. `expired` and `failed` are not decisions.

After a change to `embeddings`, a key that starts with `asksage`, or `credentials`, the owner reloads its credentials and only then answers. Reloading also removes what is gone.

## The sender

**What a save sends.** The difference between the object and what it was loaded from, not between the object and the file.

**Its own change at once.** `load()` lays the open changes over the file, so the next change has the previous one's new value as its old value.

**Order.** One message at a time; the next one goes out when the previous one is decided. A change that builds on a refused one is refused too.

**A change the user waits for** is tried for 5 seconds with the same id, every 100 ms, counted from the save or from the owner's last answer, whichever is later. That time is `expires`. The sender listens one second longer. Without an answer the file decides: if it holds every new value, the change is saved; otherwise it is dropped, the old value shows again, and the user reads that it was not saved.

**A note** is what the engine writes down for itself: `judgeFailures`, `lastModel`, `modelsSeen`, `oauthMemory`. Notes have a queue of their own, one change per message, and are tried until the owner answers. While one waits, only its newest value counts. A refused note is dropped with a line in the log. Notes that are still open when the process ends are lost.

**The answer to the user.** A request handler runs as before. Before its reply goes out, the server waits for the changes the handler made. If one was not saved, the reply is `{"ok": false, "error": "..."}` instead. Code that acts on a change waits for it first (`settingsSaved()`). A reply that is a stream has begun by then: later changes in it only reach the log.

## Secrets

`keys`, `accounts.*[].key`, `mcpServers[].token` and `collabTurnCredential` are never in a message, neither old nor new. The sender writes them into the vault first (`engine_vault.ts`, with its lock for several engines), then sends the change without them, then a note with `credentials`. Without a usable vault, or while the file still holds that key in plain text, the save is an error and nothing is changed. When the owner writes an entry whose secret is in the file, the secret stays with it.

## The owner's own saves

An object may be older than the last change from outside. The owner therefore also writes only the difference: it loads the file again and puts its changes on top, without comparing old values.

## A damaged or old file

Only the owner repairs or migrates. The others use the last copy they read, else `.bak`, else an empty profile. The owner repairs first and then compares, so a change built on the damaged state is refused rather than guessed.

A reader must not trust size and time alone: two writes in one clock tick can leave both unchanged. The TypeScript side reads a file again until it is 100 ms old.

## Tests

`desktop/settings_path.test.ts`. Two processes make 1,000 changes each and none is lost. The owner is killed again and again while 1,000 changes come in, and once for good. `desktop/settings_path_engine.test.ts` runs the real engine in both parts.
