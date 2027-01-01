# Releasing the Rust app

For the owner. The first release replaces the Electron app on installed computers. The release workflow
(`.github/workflows/release-rust.yml`) builds, signs, tries the installers, checks the files and makes a draft.
Publishing the draft is done by hand. `docs/RELEASING.md` still holds for the websites and Tahiti.

Below, `2.9.0` stands for the new version and `<sha>` for the commit that is released.

## Before the first release, once

- The workflow has to be on `master`. GitHub starts a manual workflow only from there.
- Signing. The Windows job reads the secrets `AZURE_TENANT_ID`, `AZURE_CLIENT_ID` and `AZURE_CLIENT_SECRET`. It runs
  on the r630 Windows runner in the environment `signing`. For another runner or environment, set the repository
  variable `WINDOWS_SIGNING`, for example
  `{"runner":["self-hosted","windows","r630-win"],"environment":"signing"}`.
- The Mac app has no Apple certificate. It is signed for the machine only, as 2.8.4 is.

## The release

1. Merge a pull request that raises `APP_VERSION` in `desktop/version.ts` and `version` in `desktop/package.json`,
   brings `docs/RUST-RELEASE-NOTES.md` up to date, and changes the README links to files this release no longer has:
   the two `.pkg` files, the portable exe, the Intel Mac and the arm64 AppImage. Point them at the `v2.8.4` release
   or remove them.
2. Run the full checks on `<sha>`. Two branches are needed, because a `windows/` branch runs Windows only.

   ```sh
   git push origin <sha>:refs/heads/release/v2.9.0 <sha>:refs/heads/windows/v2.9.0
   gh workflow run rust-app.yml --ref release/v2.9.0
   gh workflow run rust-app.yml --ref windows/v2.9.0
   gh workflow run engine-tests.yml --ref release/v2.9.0
   ```

   Delete both branches when all are green.
3. Turn off the Electron build. It starts on every `v*` tag and would put its own files over the release.

   ```sh
   gh workflow disable build-desktop.yml
   ```

4. Make the draft.

   ```sh
   gh workflow run release-rust.yml --ref master -f sha=<sha> -f dry_run=false
   ```

   With `dry_run` left on, everything runs but no draft is made. The files are then the artifact
   `release-rust-files` of the run.
5. Fetch the draft and check it, on Linux x86_64 with `bsdtar` installed.

   ```sh
   gh release download v2.9.0 -D set
   (cd native && cargo xtask release-check ../set 2.9.0)
   ```

   It must say that the files are complete and agree. It refuses, among other things, a version that is not above
   2.8.4 and a Windows file signed with any certificate but TECHLEAD 187 LLC's, so a test certificate too. Add
   `--unsigned-windows` only if the run was started with `allow_unsigned_windows`: it accepts a Windows file with no
   signature.

6. Do the hand tests below with these files.
7. Publish.

   ```sh
   gh release edit v2.9.0 --draft=false --latest
   ```

   From this moment installed apps see it.
8. Look that `https://github.com/mlcyclops/lucidagentide/releases/latest/download/latest.yml` names 2.9.0, and that a
   2.8.4 install offers the update.
9. Homebrew. In a pull request, copy `native/packaging/macos/lucidagentide.rb` over `Casks/lucidagentide.rb` and fill
   in the version and the output of `shasum -a 256 set/LucidAgent-mac-arm64.zip`.
10. Websites and Tahiti: sections 2 to 6 of `docs/RELEASING.md`. Do not run `publish_latest`, and leave the release
    named `latest` as it is. It holds the 2.8.4 files and is the way back.

## Hand tests

CI cannot do these. Use test computers or virtual machines: a release takes the place of the installed app.

To make an installed app take its updates from the fetched files, serve them on the test computer:

```sh
python3 -m http.server 8000 --bind 127.0.0.1 --directory set
```

and write this file, as administrator:

```json
{ "updateChannel": "feed", "updateFeedUrl": "http://127.0.0.1:8000/" }
```

| system | file |
| --- | --- |
| Windows | `%ProgramData%\LucidAgentIDE\managed-config.json` |
| macOS | `/Library/Application Support/LucidAgentIDE/managed-config.json` |
| Linux | `/etc/lucidagentide/managed-config.json` |

Delete it after the test.

### Update from a real 2.8.4 (Windows, Linux deb)

1. Install 2.8.4. Sign in, have one chat and one scheduled job.
2. Write the file above and start 2.8.4.
3. The update card appears. Install.
4. The new app starts and shows 2.9.0. The chat, the sign-in and the job are there.

With the 2.8.4 app still open at the first start of the new one, it has to ask to quit the old app.

### Setup over a running install (Windows)

1. Open the app and give an agent a task that takes a few minutes.
2. Run the new `LucidAgent-Setup.exe`.
3. Setup ends the app and installs. The app starts, the session is there, and Task Manager shows no second
   `LucidAgentIDE.exe` or `bun.exe` from the install folder.

### Session end (Windows)

1. With the app open and an agent working, sign out. Sign in and start the app.
2. Windows must not stop at "this app is preventing sign-out". The app reports no crash and the session is there.
3. Do the same with a shutdown.

### Quit and first window (macOS)

1. Unzip `LucidAgent-mac-arm64.zip` into `/Applications`, run
   `xattr -dr com.apple.quarantine /Applications/LucidAgentIDE.app`, and open it.
2. One window comes to the front and takes typing at once.
3. Quit with Cmd+Q, then in a second run from the Dock menu, then with the close button.
4. Activity Monitor shows no `LucidAgentIDE`, `bun` or `omp` left, and the next start reports no crash.

### AppImage update, both ways of starting

This needs an older Rust AppImage. Take `LucidAgent-x86_64.AppImage` from the artifact `lucid-agent-release-linux` of
a `package/` run made before the version was raised.

1. Write the file above and start the older AppImage. Update from the card.
2. It restarts as 2.9.0 in the same file. Once the window is up, no `.previous` file is left beside it.
3. Repeat from a fresh copy of the older file, started with `APPIMAGE_EXTRACT_AND_RUN=1`. The same must happen.

### SOCKS proxy

Without a managed-config file. Use the older Rust AppImage from above.

1. `ssh -D 1080 <some host>`, then start the app with `ALL_PROXY=socks5://127.0.0.1:1080`.
2. In About, check for updates. It answers that this is the latest version: the feed was read through the proxy.
3. Stop `ssh` and check again. It says that the update server could not be reached.

## The way back

1. Point "latest" at 2.8.4 again. New downloads and every app that has not updated see 2.8.4.

   ```sh
   gh release edit latest --latest
   ```

2. Revert the cask and README changes, and the websites.
3. An installed 2.9.0 is not taken back by this: no updater offers an older version. A user who needs 2.8.4 installs
   it over the new app. Its own data folder was never written to, so 2.8.4 comes back with the data it had at the
   switch. Work done in 2.9.0 after that is not in it.
4. To repair installed 2.9.0 apps, release 2.9.1.
5. Turn the Electron build on again only if an Electron release is needed:
   `gh workflow enable build-desktop.yml`.
