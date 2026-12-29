// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build/fetch-runtimes.ts — fetch + VERIFY the static `bun` + `uv` binaries the
// packaged app bundles into Resources/runtimes (see desktop/runtime.ts `bundled()`).
//
// Supply-chain posture (this repo is a provenance/security harness): runtimes are
//   1. PINNED to an exact version (no `latest` -> reproducible builds), and
//   2. VERIFIED against a committed SHA-256 before they're bundled — FAIL-CLOSED:
//      a mismatch, or a missing/placeholder hash, aborts the build.
//
// The trust anchor is the cross-check: the committed hashes below were confirmed
// equal to the vendors' OWN published checksums (bun: SHASUMS256.txt in the
// release · uv: <asset>.tar.gz.sha256) — not merely "whatever downloaded".
//
// Refresh after a version bump:
//   REFRESH=1 bun run build/fetch-runtimes.ts
//   -> downloads each archive and PRINTS its SHA-256 (writes nothing). Paste the values
//      into SPECS, AND cross-check them against the vendor's published checksums before
//      committing (so the committed hash actually means something).

import { $ } from "bun";
import { createHash } from "node:crypto";
import { chmodSync, cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { cachedRuntimeCurrent, parsePins, PINS_FILE, satisfiesMinimum } from "./runtime_pin.ts";
import { checkBundledPython, PY_OPENSSL_MIN, scannerUnicodeVersion } from "./python_floor.ts";

// Locate the extracted member by basename, recursively. Cross-platform ON PURPOSE: it replaces a
// `find … -name` shell call that on the Windows CI runner resolves to System32\find.exe (a text-search
// tool with incompatible syntax → "FIND: Parameter format not correct"), not the Unix find.
function findMember(root: string, member: string): string | null {
	for (const rel of readdirSync(root, { recursive: true }) as string[]) {
		if (rel.split(/[\\/]/).pop() === member) return join(root, rel);
	}
	return null;
}

// Pinned upstream versions — bump deliberately, then REFRESH the hashes below.
// P-SANDBOX.10 (ADR-0387): 1.3.14 -> 1.4.2. Under the Windows AppContainer, bun 1.3.14 cannot run a
// script at all ("CouldntReadCurrentDirectory" while walking the cwd's ancestors, oven-sh/bun#28220),
// and no ACL on the ancestors fixed it; 1.4.2 boots the contained omp with no extra grants (measured
// on a windows-latest runner by .github/workflows/sandbox-lab.yml).
// P-MODEL.10 (ADR-0526): 1.4.2 -> 1.4.4. omp 18.14+ declares `engines.bun >= 1.4.4` and refuses to start
// on older runtimes ("Bun runtime must be >= 1.4.4"), so the bundled runtime moves with the omp pin; the
// AppContainer smoke (appcontainer-smoke.yml reads BUN_VERSION from here) proves the contained boot.
// All five hashes below are from …/bun-v1.4.4/SHASUMS256.txt; windows-x64 was also downloaded and hashed.
const BUN_VERSION = "1.4.4"; // github.com/oven-sh/bun -> release tag bun-v<ver>
// 0.13.17: from 0.13.15 on, `uv venv --python 3.15` installs the final 3.15.3; 0.11.23 knew only a beta.
// Hashes are the per-asset .sha256 files of the release, checked against the downloaded archives.
const UV_VERSION = "0.13.17"; // github.com/astral-sh/uv -> release tag <ver>
// python-build-standalone (astral-sh): a RELOCATABLE CPython we bundle so the scanner
// interpreter is provisioned OFFLINE (air-gap, ADR-0225 / add-on ADR-A009). Without it,
// `desktop/runtime.ts` falls back to `uv venv --python 3.15`, which DOWNLOADS a managed
// Python on first run — impossible on an air-gapped host. The scanner has zero pip deps
// (scanner-sidecar/pyproject.toml `dependencies = []`), so a bare interpreter suffices.
// `install_only` archives extract to a single top-level `python/` directory.
const PY_TAG = "20261215"; // github.com/astral-sh/python-build-standalone -> release tag
const PY_VERSION = "3.15.3"; // CPython inside that tag; 3.15 is the one with the scanner's Unicode version (ADR-R008)

interface RuntimeSpec {
	readonly platform: "darwin" | "win32" | "linux"; // the process.platform this runtime targets
	readonly name: string; // output name under runtimes/ — must match runtime.ts bundled()/bundledPython()
	readonly url: string; // exact, versioned release archive URL (never `latest`)
	readonly kind: "zip" | "tgz";
	// Exactly one of `member` (copy a single executable) or `tree` (copy an extracted directory,
	// e.g. the whole relocatable Python) is set.
	readonly member?: string; // executable basename inside the archive
	readonly tree?: string; // directory inside the archive to copy wholesale to runtimes/<name>
	readonly sha256: string; // expected SHA-256 of the archive (committed + vendor-cross-checked)
}

const bunUrl = (slug: string): string =>
	`https://github.com/oven-sh/bun/releases/download/bun-v${BUN_VERSION}/bun-${slug}.zip`;
const uvUrl = (triple: string, ext: "tar.gz" | "zip" = "tar.gz"): string =>
	`https://github.com/astral-sh/uv/releases/download/${UV_VERSION}/uv-${triple}.${ext}`;
// %2B keeps the literal `+` in the asset filename (cpython-<ver>+<tag>-…) intact through the URL.
const pyUrl = (triple: string): string =>
	`https://github.com/astral-sh/python-build-standalone/releases/download/${PY_TAG}/cpython-${PY_VERSION}%2B${PY_TAG}-${triple}-install_only.tar.gz`;

const SPECS: readonly RuntimeSpec[] = [
	// macOS (both arches; runtime.ts picks by process.arch)
	{
		platform: "darwin",
		name: "bun-darwin-arm64",
		kind: "zip",
		member: "bun",
		url: bunUrl("darwin-aarch64"),
		sha256: "c240d7f0ccb90c263a849fcdb09b7ee62630d921348ed6aafda86b9d577bc510",
	},
	{
		platform: "darwin",
		name: "bun-darwin-x64",
		kind: "zip",
		member: "bun",
		url: bunUrl("darwin-x64"),
		sha256: "50a3491f73abc2fe81673171a85762d3bc2cc1680ccecadd983de99adf77977e",
	},
	{
		platform: "darwin",
		name: "uv-darwin-arm64",
		kind: "tgz",
		member: "uv",
		url: uvUrl("aarch64-apple-darwin"),
		sha256: "12d7e5283a4107716389940d8b7b9eff3e5e8152edf3cf51b26d3a7b6736b4ab",
	},
	{
		platform: "darwin",
		name: "uv-darwin-x64",
		kind: "tgz",
		member: "uv",
		url: uvUrl("x86_64-apple-darwin"),
		sha256: "eb37547e938896bcaa35fb0d7e52b41cb5f62cf4e41f5ea5cc676216e8ef25ff",
	},
	// Windows x64 — output names carry the `.exe` so they match runtime.ts bundled() (EXE = ".exe").
	{
		platform: "win32",
		name: "bun-win32-x64.exe",
		kind: "zip",
		member: "bun.exe",
		url: bunUrl("windows-x64"),
		sha256: "cd2c0fccc78f3ede1f50ca827a15f063eda13d4d150a3d0674f4f6e323d864a5",
	},
	{
		platform: "win32",
		name: "uv-win32-x64.exe",
		kind: "zip",
		member: "uv.exe",
		url: uvUrl("x86_64-pc-windows-msvc", "zip"),
		sha256: "36f0b1614657755db8782842a627bc56f293a6275cfc5d14fa2d62b215646a55",
	},
	// Linux x64
	{
		platform: "linux",
		name: "bun-linux-x64",
		kind: "zip",
		member: "bun",
		url: bunUrl("linux-x64"),
		sha256: "bf8ccbfb2b0b80159e0f9a6d15c55317add8077534dbc6130a3edb52fccb395c",
	},
	{
		platform: "linux",
		name: "uv-linux-x64",
		kind: "tgz",
		member: "uv",
		url: uvUrl("x86_64-unknown-linux-gnu"),
		sha256: "aed32e5d7f83da8d91dc5cd266791282eb2c4d0393ae825d26786d1cf72ac55c",
	},
	// Linux arm64 (P-ARM64.B). Every hash below was downloaded and then CROSS-CHECKED against the
	// vendor's own published manifest, never just self-hashed: bun against
	// …/bun-v1.4.4/SHASUMS256.txt, uv against its per-asset …tar.gz.sha256 sidecar, and CPython
	// against …/releases/download/20260623/SHA256SUMS. The method was validated by reproducing the
	// ALREADY-COMMITTED python-linux-x64 hash below (9fa869d6…) from that same SHA256SUMS file.
	{
		platform: "linux",
		name: "bun-linux-arm64",
		kind: "zip",
		member: "bun",
		url: bunUrl("linux-aarch64"),
		sha256: "baa6bb36f51d6e58561e02bbea825038a9df454f673d6d776e8bbf86f8c7850e",
	},
	{
		platform: "linux",
		name: "uv-linux-arm64",
		kind: "tgz",
		member: "uv",
		url: uvUrl("aarch64-unknown-linux-gnu"),
		sha256: "2eefc2d3869caf3d37b709ac7c06b5edf41fedae286a0c0d98f62ee20f8980b4",
	},
	// Relocatable CPython for the scanner (air-gap) — copy the whole extracted `python/` tree.
	// Hashes below were cross-checked against python-build-standalone's published SHA256SUMS
	// for release 20261215 (…/releases/download/20261215/SHA256SUMS).
	// P-RUNTIME-PY.1 (ADR-0548): 20260623 (3.12.13) carried OpenSSL 3.5.7, below the 3.5.8/3.5.9 fixes for
	// CVE-2026-84782 (High) and three Moderates; 20261026 (3.12.16) carried OpenSSL 3.5.9 and expat 2.9.0.
	// P-RUNTIME-PY.2 (ADR-0730): 20261201 (still 3.12.16) carries OpenSSL 3.5.10 and its five Low fixes.
	// ADR-R008: 20261215 (3.15.3) carries Unicode 17.0.0, the version of the scanner, and the same OpenSSL.
	{
		platform: "win32",
		name: "python-win32-x64",
		kind: "tgz",
		tree: "python",
		url: pyUrl("x86_64-pc-windows-msvc"),
		sha256: "99a8b2506ed3cf898e92b8eb1105dde2e86e22a22e107206c316edbe5082fa68",
	},
	{
		platform: "linux",
		name: "python-linux-x64",
		kind: "tgz",
		tree: "python",
		url: pyUrl("x86_64-unknown-linux-gnu"),
		sha256: "77d546b24ce1aa47a12680ce41ed6daab65f55777fe56de6592a1bab71dbe49f",
	},
	{
		platform: "linux",
		name: "python-linux-arm64",
		kind: "tgz",
		tree: "python",
		url: pyUrl("aarch64-unknown-linux-gnu"),
		sha256: "0d8b85bd41118a9fcb280fd246473671ed0ff97549cdc01908709ccb2f00ba6b",
	},
	{
		platform: "darwin",
		name: "python-darwin-arm64",
		kind: "tgz",
		tree: "python",
		url: pyUrl("aarch64-apple-darwin"),
		sha256: "9c1903c3ab5bfc0af38a946b434b03e85c5a531f4ca1d13271f599e606a52536",
	},
	{
		platform: "darwin",
		name: "python-darwin-x64",
		kind: "tgz",
		tree: "python",
		url: pyUrl("x86_64-apple-darwin"),
		sha256: "dac94977ad1c1cbf87f2fea190eae3bc088bc5bafb424db33914640a887304e9",
	},
];

const REFRESH = process.env.REFRESH === "1";
const HERE = dirname(fileURLToPath(import.meta.url));
const OUT = join(HERE, "..", "runtimes");
const hashOf = (file: string): string => createHash("sha256").update(readFileSync(file)).digest("hex");

// Same OneDrive reparse-point quirk documented in build/copy-natives.ts: `recursive: true` is supposed
// to be a no-op on an existing dir, and on a OneDrive-backed Windows path it throws EEXIST instead.
// That aborted every local `runtimes:*` run, which is the shape of build bug that only ever breaks a
// developer machine. An already-present runtimes/ is the success condition, so swallow only EEXIST.
try {
	mkdirSync(OUT, { recursive: true });
} catch (e) {
	if ((e as { code?: string }).code !== "EEXIST") throw e;
}

// electron-builder packages on the matching OS, so by default we fetch only the current platform's
// runtimes (RUNTIME_OS overrides — e.g. to pre-stage another OS's binaries). Filtering keeps a Windows
// build from downloading the mac/linux binaries it would never bundle.
const TARGET = (process.env.RUNTIME_OS ?? process.platform) as RuntimeSpec["platform"];
// Linux packages one arch per job (the x64 job and the native arm64 runner), and electron-builder copies the whole
// runtimes/ folder, so the other arch's bun, uv and Python (about 480 MB unpacked) used to ride along in every
// Linux package. Fetch only this build's arch there, and drop a cached copy of the other. macOS packs both arches
// from one job and filters per app in desktop/package.json; Windows has one arch. Re-pinning (REFRESH) stays
// whole so every hash can still be refreshed from one machine.
const LINUX_ARCH = process.env.RUNTIME_ARCH ?? process.arch;
const oneArch = (s: RuntimeSpec): boolean => REFRESH || s.platform !== "linux" || s.name.endsWith(`-${LINUX_ARCH}`);
const specs = SPECS.filter((s) => s.platform === TARGET && oneArch(s));
if (TARGET === "linux" && !REFRESH) {
	for (const s of SPECS) if (s.platform === "linux" && !oneArch(s)) rmSync(join(OUT, s.name), { recursive: true, force: true });
}
if (specs.length === 0) {
	console.warn(`fetch-runtimes: no runtime specs for platform "${TARGET}" — nothing to bundle.`);
}

// P-RUNTIME-PIN.1 (ADR-0547, issue #598): which pinned archive each runtime on disk came from. A runtime is
// reused only when its record matches the current pin; a stale or unrecorded one is fetched again.
const PINS_PATH = join(OUT, PINS_FILE);
// Read, never check-then-read (CodeQL js/file-system-race): a missing or unreadable file is "nothing recorded".
let pinsText: string | null = null;
try { pinsText = readFileSync(PINS_PATH, "utf8"); } catch { pinsText = null; }
const pins = parsePins(pinsText);

for (const spec of specs) {
	const dest = join(OUT, spec.name);
	if (!REFRESH && cachedRuntimeCurrent(existsSync(dest), pins, spec.name, spec.sha256)) {
		console.log(`runtimes: ${spec.name} (cached, pin matches)`);
		continue;
	}
	if (!REFRESH && existsSync(dest)) console.log(`runtimes: ${spec.name} on disk is not from the current pin; fetching it again`);

	const tmp = join(OUT, `.tmp-${spec.name}`);
	rmSync(tmp, { recursive: true, force: true });
	mkdirSync(tmp, { recursive: true });
	const archive = join(tmp, spec.kind === "zip" ? "a.zip" : "a.tgz");

	// Hardened fetch: force HTTPS + a modern TLS floor.
	await $`curl -fsSL --retry 3 --proto =https --tlsv1.2 -o ${archive} ${spec.url}`;
	const got = hashOf(archive);

	if (REFRESH) {
		console.log(`${spec.name}\n  url:    ${spec.url}\n  sha256: ${got}`);
		rmSync(tmp, { recursive: true, force: true });
		continue;
	}

	// FAIL-CLOSED: never bundle an unpinned/unverified binary.
	if (!spec.sha256) {
		rmSync(tmp, { recursive: true, force: true });
		throw new Error(
			`fetch-runtimes: no committed sha256 for ${spec.name}. Run "REFRESH=1 bun run build/fetch-runtimes.ts", cross-check the vendor checksum, then paste it into SPECS.`,
		);
	}
	if (got !== spec.sha256) {
		rmSync(tmp, { recursive: true, force: true });
		throw new Error(
			`fetch-runtimes: SHA-256 MISMATCH for ${spec.name}\n  expected ${spec.sha256}\n  got      ${got}\nRefusing to bundle a binary that doesn't match the committed hash.`,
		);
	}

	// Verified — safe to extract.
	if (spec.kind === "zip") {
		// Windows: the System32 bsdtar reads zip; the runner image has no `unzip` on PATH for Bun's shell
		// (the v2.8.2-beta.2 Windows build failed on it). Named by absolute path, never a PATH lookup.
		if (process.platform === "win32") await $`${join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe")} -xf ${archive} -C ${tmp}`;
		else await $`unzip -oq ${archive} -d ${tmp}`;
	} else {
		// Run from inside tmp with a RELATIVE archive name: a `C:\…` absolute path makes GNU tar
		// (Git Bash) read the drive letter as a remote `host:path` ("Cannot connect to C:"). A bare
		// `a.tgz` extracts locally under both GNU tar and Windows' bundled bsdtar.
		await $`tar xzf a.tgz`.cwd(tmp);
	}
	if (spec.tree) {
		// Copy a whole extracted directory (e.g. the relocatable Python) to runtimes/<name>.
		const srcDir = join(tmp, spec.tree);
		if (!existsSync(srcDir)) {
			rmSync(tmp, { recursive: true, force: true });
			throw new Error(`fetch-runtimes: directory "${spec.tree}/" not found in ${spec.url}`);
		}
		rmSync(dest, { recursive: true, force: true });
		// dereference: the POSIX Python tree ships `bin/python3` + `bin/python` as SYMLINKS to the real
		// `python3.15`; electron-builder DROPS those symlinks when it copies runtimes/ into the app, leaving
		// the packaged app with no `bin/python3` (the air-gap gate caught this on Linux). Copying with
		// dereference turns every symlink into a real file, so the bundled tree survives packaging intact.
		cpSync(srcDir, dest, { recursive: true, dereference: true });
		// cpSync doesn't reliably carry the exec bit; restore it on the POSIX interpreters (now real files)
		// so the packaged app can spawn them (Windows executability is by extension — no-op there).
		if (process.platform !== "win32") {
			const minor = PY_VERSION.split(".").slice(0, 2).join("."); // "3.15"
			for (const rel of ["bin/python3", "bin/python", `bin/python${minor}`]) {
				const exe = join(dest, rel);
				if (existsSync(exe)) chmodSync(exe, 0o755);
			}
		}
	} else {
		const found = findMember(tmp, spec.member!);
		if (!found) {
			rmSync(tmp, { recursive: true, force: true });
			throw new Error(`fetch-runtimes: "${spec.member}" not found in ${spec.url}`);
		}
		cpSync(found, dest);
		chmodSync(dest, 0o755);
	}
	rmSync(tmp, { recursive: true, force: true });
	pins[spec.name] = spec.sha256;
	writeFileSync(PINS_PATH, JSON.stringify(pins, null, 2) + "\n");
	console.log(`runtimes: ${spec.name} ok (sha256 verified)`);
}

// omp's `.bin/omp` shim is a bun launcher whose `.bunx` shells out to a PLAIN `bun` on PATH — but the
// bundled binary is name-suffixed (`bun-<plat>-<arch>`). On a machine with no global bun (the whole point
// of an air-gap bundle) the shim can't find it → "bun is not installed in %PATH%" → omp never starts, so
// there's no model list AND no OAuth. Emit a plain `bun[.exe]` alongside the suffixed one (same dir →
// runtime.ts puts it on PATH).
//
// The alias MUST match the arch this package targets, and picking it used to be
// `SPECS.find((s) => s.platform === TARGET && s.name.startsWith("bun-"))`. A linux build fetches BOTH
// arches into one runtimes/ dir, so `.find()` returned whichever is listed first — `bun-linux-x64` —
// and the arm64 AppImage shipped an x86-64 binary as its plain `bun`. The failure is not a missing
// file, which is why nothing spotted it by inspection: the alias exists, is executable, is ~60 MB of
// real bun. It just cannot run. exec() returns ENOEXEC, /bin/sh falls back to parsing the ELF as a
// shell script, and the whole thing surfaces as `runtimes/bun: 1: Syntax error: ")" unexpected`.
// The same hazard was latent on macOS, where it only worked because `bun-darwin-arm64` happens to be
// listed before the x64 spec and the runner is arm64.
//
// #614 (ADR-0569): and on macOS it was not only latent. One mac job packs BOTH apps from this one runtimes/
// dir, so whichever arch the alias had, the other app shipped it: the x64 app's plain bun was arm64. On macOS
// each arch therefore gets its alias in desktop/runtimes-darwin-<arch>/bun, which desktop/package.json
// `build.mac.extraResources` maps into that app's `runtimes/` only, and runtimes/ itself carries no plain bun.
if (!REFRESH) {
	const TARGET_ARCH = process.env.RUNTIME_ARCH ?? process.arch;
	const EXT = TARGET === "win32" ? ".exe" : "";
	const aliasArchs = TARGET === "darwin" ? ["arm64", "x64"] : [TARGET_ARCH];
	const aliasDir = (arch: string): string => (TARGET === "darwin" ? join(HERE, "..", `runtimes-darwin-${arch}`) : OUT);
	if (TARGET === "darwin") rmSync(join(OUT, "bun"), { force: true });
	for (const arch of aliasArchs) {
		// The win32 specs carry the extension IN the name (`bun-win32-x64.exe`), which the old
		// `startsWith("bun-")` match tolerated and an exact match does not. Caught on the first local run
		// by the fail-closed throw below, which is the entire argument for having it.
		const wanted = `bun-${TARGET}-${arch}${EXT}`;
		const suffixedBun = SPECS.find((s) => s.platform === TARGET && s.name === wanted);
		if (!suffixedBun) {
			// Fail closed rather than aliasing a foreign arch: a package whose omp cannot start has no
			// models and no OAuth, and that is worse than a build that stops here and says why.
			throw new Error(
				`fetch-runtimes: no bun spec named "${wanted}" for ${TARGET}-${arch}; ` +
					`cannot emit the plain bun alias omp's shim needs (have: ` +
					`${SPECS.filter((s) => s.platform === TARGET && s.name.startsWith("bun-")).map((s) => s.name).join(", ")})`,
			);
		}
		const src = join(OUT, suffixedBun.name);
		const dir = aliasDir(arch);
		if (dir !== OUT) mkdirSync(dir, { recursive: true }); // OUT exists (and the OneDrive EEXIST quirk above)
		const alias = join(dir, `bun${EXT}`);
		// Copy UNCONDITIONALLY. The old `!existsSync(plain)` guard meant a stale alias from an earlier
		// build of a DIFFERENT arch was kept, so the wrong-arch bug could not be fixed by rebuilding.
		if (existsSync(src)) {
			cpSync(src, alias);
			chmodSync(alias, 0o755);
			console.log(`runtimes: bun (plain alias for the omp shim -> ${suffixedBun.name}${dir === OUT ? "" : `, in ${dir}`})`);
		}
	}
	const plain = join(aliasDir(TARGET_ARCH), `bun${EXT}`);
	// P-RUNTIME-PIN.1 (ADR-0547, issue #598): the bundled Bun must satisfy the bundled omp's `engines.bun`, or
	// the packaged app's agent never starts. Checked by running it, so only when it is this machine's own
	// platform and arch (a cross-staged runtime cannot run here).
	if (TARGET === process.platform && TARGET_ARCH === process.arch) {
		const ompPkg: unknown = JSON.parse(readFileSync(join(HERE, "..", "..", "node_modules", "@oh-my-pi", "pi-coding-agent", "package.json"), "utf8"));
		const engines = ompPkg && typeof ompPkg === "object" && "engines" in ompPkg ? ompPkg.engines : null;
		const range = engines && typeof engines === "object" && "bun" in engines && typeof engines.bun === "string" ? engines.bun : null;
		const version = (await $`${plain} --version`.text()).trim();
		// No declared range is not "any bun will do": the check could not run, and a check that cannot run must
		// not read as a pass. Stop, so a person looks at what omp now requires.
		if (range === null) {
			throw new Error(`fetch-runtimes: the bundled omp declares no engines.bun, so the bundled bun ${version} cannot be checked against it. Read omp's package.json for what it needs now and update this check.`);
		}
		if (!satisfiesMinimum(version, range)) {
			throw new Error(`fetch-runtimes: the bundled bun is ${version}, but omp needs bun ${range}; the packaged agent would not start. Raise BUN_VERSION.`);
		}
		console.log(`runtimes: bundled bun ${version} satisfies omp's engines.bun ${range}`);
	}
	// P-RUNTIME-PY.1 (ADR-0548): run the bundled CPython and read what it carries. A tree that is not
	// PY_VERSION (a stale cached runtimes/ dir) or whose OpenSSL is below PY_OPENSSL_MIN stops the build:
	// the pin said 3.12.13 for months while its OpenSSL 3.5.7 collected a High CVE, and nothing read it.
	// Only for this machine's own platform and arch (a cross-staged runtime cannot run here).
	const py = SPECS.find((s) => s.platform === TARGET && s.name === `python-${TARGET}-${TARGET_ARCH}`);
	if (py && TARGET === process.platform && TARGET_ARCH === process.arch) {
		const exe = join(OUT, py.name, ...(TARGET === "win32" ? ["python.exe"] : ["bin", "python3"]));
		const probe = await $`${exe} -I -c ${"import json, platform, ssl, unicodedata; print(json.dumps({'python': platform.python_version(), 'openssl': ssl.OPENSSL_VERSION, 'unicode': unicodedata.unidata_version}))"}`.text();
		const refusal = checkBundledPython(probe, PY_VERSION, PY_OPENSSL_MIN, scannerUnicodeVersion(readFileSync(join(HERE, "..", "..", "scanner-sidecar", "unicode_data.py"), "utf8")));
		if (refusal) throw new Error(`fetch-runtimes: ${py.name}: ${refusal}`);
		console.log(`runtimes: ${py.name} is CPython ${PY_VERSION} with OpenSSL >= ${PY_OPENSSL_MIN} and the scanner's Unicode version`);
	}
}

console.log(
	REFRESH
		? "runtimes: refresh done — paste the printed hashes into SPECS + cross-check vs vendor checksums."
		: `runtimes: verified + bundled into ${OUT}`,
);
