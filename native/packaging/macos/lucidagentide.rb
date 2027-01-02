# frozen_string_literal: true

# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1
#
# The cask Casks/lucidagentide.rb becomes at the release that switches macOS to the Rust app. Until then that file
# stays as it is. What changes at the switch:
#   - Apple silicon only: one sha256, no `arch`, and `depends_on arch:`; the Rust app has no Intel build.
#   - macOS 13 or newer, what the app's Info.plist asks.
#   - `zap` also removes the Rust app's data folders, LucidAgentIDE and LucidAgentIDE-<port>. The old folder stays in
#     the list: the Rust app copies it once and never writes into it.
#   - The update-cask job of the release workflow writes one version and one sha256.
# The app's name, bundle id, `lucid` path and the quarantine step are as before, so `brew upgrade` replaces the
# Electron app in place.

cask "lucidagentide" do
  version "VERSION"
  sha256 "SHA256_OF_LucidAgent-mac-arm64.zip"

  url "https://github.com/mlcyclops/lucidagentide/releases/download/v#{version}/LucidAgent-mac-arm64.zip"
  name "LucidAgentIDE"
  desc "Fail-closed security, provenance, and memory layer around oh-my-pi (omp)"
  homepage "https://github.com/mlcyclops/lucidagentide"

  livecheck do
    url :url
    strategy :github_latest
  end

  depends_on arch: :arm64
  depends_on macos: ">= :ventura"

  app "LucidAgentIDE.app"
  binary "#{appdir}/LucidAgentIDE.app/Contents/Resources/repo/bin/lucid"

  # The app has an ad-hoc signature, no Apple one: without this Gatekeeper refuses its first start.
  postflight_steps do
    run "/usr/bin/xattr", args: ["-dr", "com.apple.quarantine", "/Applications/LucidAgentIDE.app"]
  end

  uninstall quit:    "com.lucidagentide.desktop",
            pkgutil: "com.lucidagentide.desktop"

  # Scheduled jobs' LaunchAgents go on zap only: `brew upgrade` runs `uninstall` too, and keeps armed jobs.
  zap script: {
        executable: "/bin/sh",
        args:       ["-c", 'for f in "$HOME"/Library/LaunchAgents/com.techlead187.lucid.job.*.plist; do [ -e "$f" ] || continue; launchctl bootout "gui/$(id -u)" "$f" 2>/dev/null; done; true'],
      },
      trash:  [
        "~/Library/LaunchAgents/com.techlead187.lucid.job.*.plist",
        "~/Library/Application Support/LucidAgentIDE",
        "~/Library/Application Support/LucidAgentIDE-*",
        "~/Library/Application Support/lucidagentide-desktop",
        "~/Library/Application Support/lucidagentide-desktop-*",
        "~/Library/Caches/com.lucidagentide.desktop",
        "~/Library/Caches/com.lucidagentide.desktop.ShipIt",
        "~/Library/Logs/LucidAgentIDE",
        "~/Library/Preferences/com.lucidagentide.desktop.plist",
        "~/Library/Saved Application State/com.lucidagentide.desktop.savedState",
      ]
end
