# Chrome browser relay: what LUCID installs and what an Intune admin sets

LUCID Agent IDE ships omp 19's Chrome browser relay. It lets the agent drive the user's own, already signed-in
Chrome through an extension. omp 19 replaced the old fixed shared relay port with a **per-user native-messaging
host**: Chrome starts the host on demand, and the host serves the relay on a **loopback port the operating
system assigns**. There is no fixed port to open, allowlist or firewall.

This page covers what LUCID writes on a machine, how the extension id is derived (and how to make it the same on
every machine), the LUCID policy keys, and the Chrome policies an Intune administrator sets.

The relay is separate from LUCID's own collaboration relay (ports 8790 and 8791). Nothing here touches that.

## What LUCID installs

Per user, never per machine, and never with elevation:

| Piece | Where | Written by |
|---|---|---|
| Extension folder | `%USERPROFILE%\.omp\browser-relay\extension` by default, or the folder in `browserRelayExtensionDir` | `omp browser-relay install --dir <folder>` (LUCID's bundled omp) |
| Host launcher | `%USERPROFILE%\.omp\browser-relay\lucid\native-host.cmd` (macOS and Linux: `native-host`) | LUCID |
| Host manifest (Windows) | `%USERPROFILE%\.omp\browser-relay\lucid\sh.omp.browser.json` | LUCID |
| Registration (Windows) | `HKCU\Software\Google\Chrome\NativeMessagingHosts\sh.omp.browser`, default value = LUCID's manifest path | LUCID (`reg.exe add`) |
| Registration (macOS and Linux) | `NativeMessagingHosts/sh.omp.browser.json` in each Chromium browser's user data folder (Chrome, Chrome Beta, Dev and Canary, Chromium, Brave), `path` = LUCID's launcher | LUCID |

omp's own installer also writes its launcher and manifest one folder up (`%USERPROFILE%\.omp\browser-relay`).
LUCID removes omp's launcher and points the registration at its own files, for the reason below.

The native host name is `sh.omp.browser`. The manifest is the standard Chrome native-messaging manifest:

```json
{
  "name": "sh.omp.browser",
  "description": "omp browser native messaging host",
  "path": "C:\\Users\\<user>\\.omp\\browser-relay\\lucid\\native-host.cmd",
  "type": "stdio",
  "allowed_origins": ["chrome-extension://<extension id>/"]
}
```

`allowed_origins` is what Chrome enforces: only the listed extension ids may open the host.

### The launcher runs LUCID's gated launcher, not plain omp

The host does more than relay CDP: when the user opens omp's Chrome side panel and starts a chat, the host starts
an agent session as `<its own command> --mode rpc`. With omp's own launcher that is plain omp, a session without
LUCID's security gate. LUCID's launcher therefore runs LUCID's bun with `harness/launcher/lucid_acp.ts
browser-relay native-host`: the launcher's fail-closed preflight (security gate present, scanner reachable), then
omp's host inside that process. Every side-panel session the host starts comes back through
`lucid_acp.ts --mode rpc`, which runs omp with the same gate, MCP result gate, `--config` overlay and appended
policy as LUCID's own chat, or refuses to start. A dead scanner means Chrome gets no host at all.

omp repoints its registered host at its own launcher on the first launch of every new omp version, but only while
its own launcher file exists. LUCID removes that file, so an omp upgrade leaves LUCID's registration alone. If
something re-creates it (for example the user runs a global `omp browser-relay install`), Settings shows **needs
repair**, the engine repairs it at its next start, and **Repair** does it at once, keeping every extension id
already admitted. Under policy `user` the engine only repairs a host the user already installed; it never
installs one.

## The extension id

omp's extension manifest has no `key`, so Chrome derives the id from the **absolute path of the unpacked
folder** when the folder is loaded (SHA-256 of the path, first 128 bits, written as letters a to p; on Windows the
path is hashed as UTF-16LE with the drive letter upper-cased). The consequences:

- The same folder path gives the same id on every machine.
- A different path, including another user's profile folder, gives a different id.
- Moving or renaming the folder changes the id. On Windows the folder name's case matters; only the drive letter's
  case does not.

With the default per-user folder (`C:\Users\<name>\.omp\browser-relay\extension`) every user has a different id,
which an allowlist cannot name. To get **one fixed id** for the fleet, set `browserRelayExtensionDir` to a
machine-wide folder, for example `C:\ProgramData\LucidAgentIDE\relay-extension`. Settings shows the id for the
folder in effect, with a Copy button, so you can read it from one reference machine.

## LUCID policy keys

Set these in `managed-config.json` (`C:\ProgramData\LucidAgentIDE\managed-config.json`, the macOS and Linux
equivalents) or as registry values under `HKLM\Software\Policies\LucidAgentIDE` (Intune custom OMA-URI or GPO).
The file wins per setting when both exist. LUCID only reads them.

| `managed-config.json` | Registry value (`REG_SZ`) | Values | Meaning |
|---|---|---|---|
| `browserRelay` | `BrowserRelay` | `off`, `user`, `auto` | `off`: the relay cannot be installed from Settings, and `auto` does nothing. `user` (default when absent): the user installs it from Settings. `auto`: LUCID registers the host at engine start. |
| `browserRelayExtensionDir` | `BrowserRelayExtensionDir` | an absolute folder path | The extension folder, so the extension id is fixed. A relative path is ignored. |

Details:

- A `browserRelay` value that is present but is not `off`, `user` or `auto` is treated as `off`. The relay lets an
  agent drive a signed-in browser, so a typo never switches it on.
- `auto` is idempotent: if the host is already registered, runs LUCID's gated launcher, and admits the folder's id,
  nothing is written and no process is started. It never loads the extension into Chrome (that can restart the
  browser).
- With `off`, the Install button is disabled and the engine refuses the request with the reason.

### A folder the user cannot write

If `browserRelayExtensionDir` is not writable by the user (a locked machine-wide folder), LUCID does not run omp's
installer. It registers the host only, admitting the id of that folder plus any ids already admitted, and leaves
the extension files alone. You provision the folder once, as an administrator or with your deployment tool:

```powershell
& "<LUCID's omp.exe>" browser-relay install --no-chrome --dir "C:\ProgramData\LucidAgentIDE\relay-extension"
```

Use the omp your LUCID install ships (`resources\repo\node_modules\.bin\omp.exe` in the install folder).
Because the folder is then not in the user's omp install registry, omp's own refresh does not update it: re-run
the command after a LUCID update that changes the omp version. A writable folder updates itself.

## Chrome policies for Intune

Chrome policy can allow the extension and the host. It **cannot force-load an unpacked folder**:
`ExtensionInstallForcelist` needs a CRX and an update URL, which omp's extension does not have. Each user loads
the folder once (Settings, **Install and open in Chrome**, or chrome://extensions then **Load unpacked**); after
that omp reloads it by itself.

| Chrome policy | Set it to | Why |
|---|---|---|
| `ExtensionInstallAllowlist` | the extension id (list) | Needed if your baseline blocks extensions with `ExtensionInstallBlocklist` set to `*`. |
| `NativeMessagingAllowlist` | `sh.omp.browser` (list) | Needed if your baseline blocks hosts with `NativeMessagingBlocklist` set to `*`. |
| `NativeMessagingUserLevelHosts` | enabled (the default) | The host is registered per user (HKCU). Disabling user-level hosts blocks it. |
| `ExtensionDeveloperModeSettings` | allow developer mode | Only if your baseline blocks it: Load unpacked needs developer mode on chrome://extensions. |

Check the policy names against your Chrome version's policy list; Chrome retires and renames some of them.

Intune, in short: create a Settings Catalog or ADMX-backed profile for Google Chrome with the three allowances
above, using the id from Settings (or from a reference machine that uses the fixed folder). Then deploy the two
LUCID keys.

## No port to open

The relay host binds `127.0.0.1` on a port the OS picks when it starts, and publishes it as a record named
`<pid>-<port>` in `%USERPROFILE%\.omp\browser-relay\endpoints`. Only the local machine reaches it. No inbound
firewall rule, no fixed port, no shared port between users. Two users on one machine (terminal server) each get
their own host and their own port.

## Checking a machine

```powershell
reg query "HKCU\Software\Google\Chrome\NativeMessagingHosts\sh.omp.browser" /ve
Get-Content "$env:USERPROFILE\.omp\browser-relay\lucid\sh.omp.browser.json"
Get-Content "$env:USERPROFILE\.omp\browser-relay\lucid\native-host.cmd"
```

The registry value must name LUCID's manifest, the manifest's `path` must be LUCID's launcher, `allowed_origins`
must contain the fleet's extension id, and the launcher must run LUCID's bun with `harness\launcher\lucid_acp.ts`.

The Settings card (Connectors, **Chrome browser relay**) reports the same facts: registered or not, the launcher
target and whether it is LUCID's gated launcher, the admitted ids, the extension folder and its id, live relay endpoints, and
the managed policy in effect. Its states:

| State | Meaning | Fix |
|---|---|---|
| Not installed | The host is not registered for this user. | **Install** (or `BrowserRelay` = `auto`). |
| Needs repair | Registered, but the launcher is not LUCID's gated launcher (plain omp would start ungated side-panel sessions), the manifest does not admit the folder's id, or the folder has no extension. | **Repair**, or restart LUCID. |
| Registered | All of the above are right. The relay appears once Chrome has the extension loaded and connects. | none |
| Not available | The platform has no supported Chromium host registration. | none |

## References

- `desktop/browser_relay_host.ts`: status, install, start-time repair and auto registration.
- `harness/launcher/lucid_acp.ts`: `browser-relay native-host` and `--mode rpc`, the gated host and its sessions (ADR-0724).
- `desktop/managed_config.ts`: `managedBrowserRelay`.
- `docs/WINDOWS-ENTERPRISE-DEPLOYMENT.md`: where the managed policy file and registry key live.
