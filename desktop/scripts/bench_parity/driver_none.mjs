// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Driver for any binary: no in-app access, so only the metrics Core measures from outside exist.

export function createDriver() {
  const no = (what) => () => {
    throw new Error("driver none has no " + what);
  };
  return {
    name: "none",
    capabilities: { paint: false, interactive: false, views: false, frames: false, input: false, scroll: false },
    launchSpec({ appCmd, port }) {
      return { cmd: appCmd[0], args: appCmd.slice(1), env: { LUCID_PORT: String(port) } };
    },
    async attach() {
      return {
        firstMeaningfulPaint: no("paint signal"),
        interactive: no("interactive signal"),
        listViews: () => [],
        openView: no("views"),
        closeView: no("views"),
        sampleFrames: no("frame sampling"),
        seedTranscript: no("transcript"),
        keyToPaint: no("input"),
        scrollFrames: no("scroll"),
        async quit() {},
      };
    },
  };
}
