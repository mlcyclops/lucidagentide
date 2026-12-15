# Releasing LUCID

A release is not done when the tag builds. It is done when every place that names the current version names the new
one, and `bun tools/release_sites_check.ts` passes against the live sites. Do every step below in the same session as
the tag.

## Pricing rule (every site)

No add-on, plugin, world, partner-app or subscription price appears on a marketing page: lucid-agents.com, the docs
site, techlead187.com, this README, or any `llms.txt`. Visitors meet the product first; a price next to LUCID also
suggests the free LUCID Agent IDE costs money. Prices appear only on explicit sales pages that check out through Stripe
(store.lucid-agents.com/buy), and there only behind a **Show price** disclosure. The app's own Plugins drawer may show
prices.

No product price is written in this repository at all: not in code, docs, ADRs, status files, tests, demos or comments.
This repo is public. The add-on repo's `BD/PRICING.md` (TechLead187/lucidagentIDEaddon) is the price book, and Stripe's
active price per catalog item is what is charged. The Plugins drawer and the Remote PWA read that price at runtime from
the add-on `getPrices` callable (ADR-0811); an item it does not return shows no number. Write "a one-time purchase",
"a monthly subscription" or a pointer to the price book instead of a figure. Model and provider token prices are not
our pricing and are exempt.

## 1. This repo (mlcyclops/lucidagentide)

1. `git fetch --all --prune`; master must match origin. Merge the PRs that ship in the release first.
2. On a `release/vX.Y.Z` branch:
   - `desktop/package.json` `version` and `desktop/version.ts` `APP_VERSION`, with its changelog comment line.
   - `desktop/renderer/release_notes.ts`: a new entry, or `quiet: true` when there is nothing new to picture (a 2.7.1
     install still sees every skipped beta's highlights).
   - `README.md`: the "New in vX.Y.Z" section in plain language, the downloads line, the release-notes link, and
     `tools/readme_images.test.ts` `CURRENT_RELEASE` (its test requires "vX.Y.Z is the current stable release").
   - `PROGRESS.md`: the release-cut entry.
3. PR, green CI, merge. Tag the merge commit: `git tag -a vX.Y.Z <sha> -m "LUCID vX.Y.Z (stable)"`, push the tag.
4. When the tag's "Build desktop installers" run is green: merge the `chore/cask-vX.Y.Z` Homebrew pin PR, then run
   the workflow with `publish_latest` so installed apps see the update:
   `gh workflow run build-desktop.yml --ref master -f publish_latest=true`.

## 2. lucid-agents.com and the store (TechLead187/lucidagentIDEaddon, `main`)

Work in a worktree off `origin/main` (the main checkout is often on a Tahiti branch).

- `website/public/index.html`: hero download button, the release strip, the `#release` cards and their direct
  `releases/download/vX.Y.Z/...` links, JSON-LD `softwareVersion`.
- `website/public/learn.html` and `website/public/llms.txt`: version, "what's new" section, `superseded by` lines,
  the versioned `.msi`, `.appx`, `.deb` and `.rpm` file names.
- `website/firebase-public/buy/catalog.js` `MIN_APP`: empty once the stable release runs every item.
- Regenerate the drawer and packs (`bun website/build-plugins.ts`, `bun website/build-packs.ts`); they must leave the
  pages unchanged apart from the catalog change.
- A merge to `main` deploys (`deploy-website.yml`).

## 3. docs.lucid-agents.com (mlcyclops/lucid-agent-docs, `main`)

- `src/components/links.ts` `LATEST_VERSION`. The install pages' big download buttons point at
  `/releases/latest/download/`, so they need no change.
- The versioned file names in `get-started/install-windows.mdx` and `install-linux.mdx`, and any count that changed
  (worlds, models).
- `bun run check` must pass. A merge to `main` deploys.

## 4. techlead187.com (mlcyclops/TECHLEAD187, `main`)

Rules in that repo's AGENTS.md (invariant 12, ADR-0040).

- `public/index.html`: the LUCID card (latest release, release date, test count, Get LUCID button, release-notes
  link), the SoftwareApplication JSON-LD (`softwareVersion`, `datePublished`, `downloadUrl`), both FAQ answers, the
  meta description and keywords, the founder line.
- `public/llms.txt`: the LUCID entry.
- `LUCID_STORE_DIR=<worktree of lucidagentIDEaddon main> node scripts/sync-plugins.mjs` to refresh the plugin drawer.
- `bash scripts/check-style.sh` must pass. A merge to `main` deploys.

## 5. Lucid Tahiti and its Intune package (TechLead187/lucidagentIDEaddon)

Standing owner decision: on every full new version, and after any significant security fix, repin Tahiti and build a
new Intune package in the same session. Do not ask first; the answer is yes.

1. In a worktree off `origin/main`: set `distro/tahiti/core.lock` to the new tag and `git rev-parse <tag>^{commit}`,
   then `bun distro/src/cli.ts fetch|check|prepare tahiti <dir>` (`distro/README.md`, "Bump core"). Re-base any
   patch that no longer applies (apply the earlier ones, fix the rejected hunk, regenerate that patch with
   `git diff --cached`); delete a backport seam once core carries it.
2. In the prepared tree: `bun install`, `cd desktop && bun install`, `bun test distro/ build_flavor.test.ts
   build/electron-builder.creator.test.ts build/release_identity.test.ts`, `bun ../tools/typecheck.ts -p
   tsconfig.json`. In the add-on: `cd distro && bun run test && bun run typecheck`.
3. Name the release `tahiti-v<x.y.z>-<n>` in `docs/tahiti/deployment-manifest.json`,
   `iac/compliance-island/Install-LucidTahiti.ps1` and `iac/compliance-island/managed-installers.psd1`; ADR and
   PROGRESS entry. PR, green `distro-drift`, merge.
4. Tag `tahiti-v<x.y.z>-<n>` on the merge commit and push it as mlcyclops: `build-tahiti.yml` signs and publishes
   the GitHub Release.
5. Build the Intune Win32 package from that release:
   `pwsh -File iac/intune/win32/Build-LucidIntunePackage.ps1 -Tag tahiti-v<x.y.z>-<n> -IntuneWinAppUtil
   "$env:LOCALAPPDATA\LucidIntune\tools\IntuneWinAppUtil.exe"`, then attach `LucidTahiti-Setup.intunewin`,
   `Detect-LucidTahiti.ps1` and `app-definition.json` to the Tahiti GitHub Release so the owner pulls them from the
   Tahiti environment and publishes with `Publish-LucidIntunePackage.ps1`.

## 6. Prove it on the live sites

```bash
bun tools/release_sites_check.ts
```

It reads `APP_VERSION`, fetches each live page above plus the GitHub latest release, and fails when a page does not
name the version or a marketing page shows an add-on price. Run it after every deploy finishes.
