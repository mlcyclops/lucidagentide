# App updates in the Rust app

How the Rust app updates itself, and where it differs from the Electron app (`desktop/updater.ts`,
`desktop/update_loop.ts`). Crates: `lucid-updater` (check, download, verify, install), `lucid-app` `src/update.rs`
(when, what the card says, lanes), `lucid-ui` (the card), `lucid-features` `update_lanes` (the prompt).

## What runs where

| Install (`resources/install-kind`) | New version |
| --- | --- |
| `nsis` | downloads, runs the Setup with `--updated /S --force-run`, comes back |
| `appimage` | downloads, replaces the file with one rename, starts it; the old file stays as `<name>.previous` until the new one reached its engine |
| `msi`, `mac-zip`, `deb`, `rpm`, `folder` or no file | a card names the version and how to get it, with "Open download page" |
| a folder LUCID may not write | the same card |
| Windows build without a signature | the same card, saying so |

A source checkout, a preview (identity port 5329) and `updateChannel: managed` start no update loop at all, so
they make no request and About has no button.

The feed is `latest.yml`, `latest-linux.yml` or `latest-mac.yml` from the GitHub release, or from
`updateFeedUrl` with `updateChannel: feed`. A prerelease build reads `releases.atom` and takes its own channel
or a stable release, as electron-updater did. Every request and every redirect stays on `github.com`,
`objects.githubusercontent.com` and `release-assets.githubusercontent.com` (https), or on the mirror's own
origin. The proxy of `HTTPS_PROXY`, `ALL_PROXY` or the system is used, HTTP or SOCKS (4, 4a, 5; the proxy looks
names up, except with `socks4://`). A feed that is not read after 2 minutes counts as unreachable.

The feed decides what is offered: when a release is withdrawn, the card for it gives way to the version the feed
names now, or goes. A download is removed only when no card offers it any more.

An AppImage is replaced only when the running program lies in the AppImage's own mount (`APPDIR`). Unpacked and
started by hand, LUCID shows the card with the download page.

## Way back

Before an install, `updates/installed.json` notes both versions and the file that was replaced (the
`.previous` AppImage, or the Setup of the running version if the updater had downloaded it). The next start
that reaches the engine removes the note. If the new version's engine does not start, or its package is not
complete, the failure screen names the previous version, the kept file and the download page. If an install did
not take, the old version starts again and says why. There is no launcher that switches versions by itself
(ADR-0744 is not accepted).

A user who starts the version before again is told so once. The version left behind is then offered only after
"Check for updates"; a newer one is offered as always. From a `.previous` AppImage the new version takes the place
of the original file, which the menu entry starts, and `.previous` stays until that version reached its engine.

A new version that crashes before it draws a window cannot say anything. The kept file and the release page are
the way back then.

## Differences from the Electron app

- Downloads resume with a range request; electron-updater's blockmap (differential) download is not ported, so
  every update downloads the whole file.
- While the "ready" card waits, the 4 hour check still runs, and a newer version renames the card.
- "Stay" at the close question after a restart choice lifts the install commit and snoozes the card for a day.
- The close question counts every working agent, also the ones that keep running through an update.
- The progress estimate does not read the CPU load.
- Error notices say why (no network, full disk, wrong hash), not only that the download failed.
- An older release takes the place of a newer one on the card when the feed goes back to it. The old app kept the
  newer one, which the feed no longer had.
- The update policy is read once, at the start, as in the old app: a change to `managed` counts from the next start.
- The hold on new agents before an install lives in the engine. An engine that restarts while the close question is
  open drops it, and the agents are not read again.
- The macOS Help menu has no "Check for Updates" item; About has the button.
- macOS and MSI, deb and rpm installs are told how to update; they install nothing.

## Why new dependencies

`hyper` with `hyper-rustls` (ring) and `rustls-platform-verifier` for https: the workspace had no TLS client.
Turning TLS on in the workspace `reqwest` without a default crypto provider would break its other clients.
`base64` and `sha2` read the feed's hashes, `url` checks addresses, `windows-sys` asks Windows about the
signature.
