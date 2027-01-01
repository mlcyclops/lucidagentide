// Differential cases for desktop/build_flavor.ts. Output: { <fn>: [{ input, output }] }.
import {
  AGENT_FLAVOR, CREATOR_FLAVOR, UI_MODES, buildInfoView, flavorInfo, normalizeBuildFlavor, normalizeUiMode,
  resolveBuildFlavor, uiModePosture, type BuildRuntimeInfo,
} from "../../../../../desktop/build_flavor.ts";

const RAWS: unknown[] = [
  "creator", "Creator", " CREATOR\t", "agent", "", "  ", "creatorr", "creat or", null, 7, true, {}, ["creator"],
  "ＣＲＥＡＴＯＲ", "\u00a0creator\u00a0", "\ncreator\n", "plan", "ask", "ASK ", " Plan", "bogus",
];

export function cases(): unknown {
  const normalizeFlavor = RAWS.map((input) => ({ input, output: normalizeBuildFlavor(input) }));

  const flavor = (["agent", "creator"] as const).map((input) => ({ input, output: flavorInfo(input) }));

  const resolve = [
    { env: { LUCID_BUILD_FLAVOR: "creator" }, pkg: null },
    { env: {}, pkg: "creator" },
    { env: { LUCID_BUILD_FLAVOR: "agent" }, pkg: "creator" },
    { env: { LUCID_BUILD_FLAVOR: "creator" }, pkg: "agent" },
    { env: { LUCID_BUILD_FLAVOR: "creator" }, pkg: "  " },
    { env: { LUCID_BUILD_FLAVOR: "creator" }, pkg: 7 },
    { env: { LUCID_BUILD_FLAVOR: "creator" }, pkg: "garbage" },
    { env: { LUCID_BUILD_FLAVOR: "  " }, pkg: null },
    { env: { LUCID_BUILD_FLAVOR: " Creator " }, pkg: "" },
    { env: { lucid_build_flavor: "creator" }, pkg: null },
    { env: null, pkg: null },
    { env: null, pkg: " CREATOR " },
    { env: { LUCID_BUILD_FLAVOR: "creatorx" }, pkg: null },
  ].map((input) => ({ input, output: resolveBuildFlavor(input.env, input.pkg ?? undefined) }));

  const uiMode = [true, false].flatMap((creatorBuild) =>
    RAWS.map((raw) => ({ input: { raw, creatorBuild }, output: normalizeUiMode(raw, creatorBuild) })),
  );

  const posture = UI_MODES.map((input) => ({ input, output: uiModePosture(input) }));

  const runtimes: { flavor: "agent" | "creator"; runtime: BuildRuntimeInfo }[] = [
    { flavor: "agent", runtime: { version: "2.8.2", port: 5319, dataRoot: "/data", settingsFile: "/data/lucid-gui.json", personalDir: "/data/personal", platform: "win32" } },
    { flavor: "creator", runtime: { version: "1.14.0", port: 5320, dataRoot: "/data/LucidCreator", settingsFile: "/s", personalDir: "/p", platform: "darwin" } },
    { flavor: "agent", runtime: { version: "", port: 0, dataRoot: "", settingsFile: "", personalDir: "", platform: "" } },
    { flavor: "creator", runtime: { version: "9.9.9-beta.1", port: 65535, dataRoot: "C:\\Users\\Ünï\\AppData", crashDumpDir: "C:\\dumps", settingsFile: "C:\\s.json", personalDir: "C:\\p", platform: "win32" } },
    { flavor: "agent", runtime: { version: "1", port: 5400, dataRoot: "/d", settingsFile: "/s", personalDir: "/p", platform: "linux", portRolledFrom: 5319, portRollHolder: "bun (pid 42)" } },
    { flavor: "agent", runtime: { version: "1", port: 5319, dataRoot: "/d", settingsFile: "/s", personalDir: "/p", platform: "linux", portRolledFrom: null } },
    { flavor: "agent", runtime: { version: "1", port: 5319, dataRoot: "/d", settingsFile: "/s", personalDir: "/p", platform: "linux", capabilities: ["github", "terminal"] } },
    { flavor: "creator", runtime: { version: "1", port: 5320, dataRoot: "/d", settingsFile: "/s", personalDir: "/p", platform: "darwin", capabilities: [] } },
    { flavor: "creator", runtime: { version: "1", port: 5320, dataRoot: "/d", settingsFile: "/s", personalDir: "/p", platform: "darwin", capabilities: ["terminal", "github", "terminal"] } },
    { flavor: "agent", runtime: { version: "1", port: 5319, dataRoot: "/d", crashDumpDir: "", settingsFile: "/s", personalDir: "/p", platform: "linux", portRollHolder: "" } },
  ];
  const view = runtimes.map((input) => ({ input, output: buildInfoView(input.flavor === "creator" ? CREATOR_FLAVOR : AGENT_FLAVOR, input.runtime) }));

  return {
    normalizeBuildFlavor: normalizeFlavor,
    flavorInfo: flavor,
    resolveBuildFlavor: resolve,
    normalizeUiMode: uiMode,
    uiModePosture: posture,
    buildInfoView: view,
  };
}
