// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

// pi-tui joined the pin set at 18.2.6: omp 18.2.5 moved the status-line context-usage helpers (used
// by harness/prompt/prompt_audit.ts) out of pi-coding-agent's subpaths and into pi-tui, so the five
// packages must move in lockstep or the Tokenizer type identity splits across two copies.
// pi-catalog joined with R-07 (#347): harness/omp/provider_catalog.test.ts pins its provider universe.
const PACKAGES = ["pi-agent-core", "pi-ai", "pi-catalog", "pi-coding-agent", "pi-tui", "pi-utils"].map(name => `@oh-my-pi/${name}`);
const REGRESSION = "harness/prompt/prefix_compaction.test.ts";
const VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const SUPPORTED = /^const SUPPORTED_OMP = "([^"]+)";\r?$/gm;
const LEGACY = 'session.settings.set("compaction.strategy", "context-full");';
// omp 18.4 removed `Settings.set`; the regression writes the registered setting through its own
// `override` (ADR-0422). The probe failed every run from 18.4.4 on (issue #491: "18.6.1 fails") because
// it still looked for the `Settings.set` spelling and threw before installing a candidate. Both
// spellings are recognized, so the pre-18.4 history still migrates and the current one is found.
const ORDERED = 'cfgCompactionMethodOrder.override(session.settings, ["soft"]);';
const COMPACTION_SETTING = /(?:session\.settings\.set\("compaction\.(?:strategy|methodOrder)"|cfgCompactionMethodOrder\.override\(session\.settings,)[^\r\n]*/g;

export function exactVersion(value) {
	if (typeof value !== "string" || !VERSION.test(value)) {
		throw new Error("omp probe requires one exact stable x.y.z version, not a range or prerelease");
	}
	return value;
}

function packagePin(manifest) {
	const pin = exactVersion(manifest.dependencies?.[PACKAGES[0]]);
	for (const name of PACKAGES) {
		if (manifest.dependencies?.[name] !== pin) throw new Error(`All omp pins must agree: ${name}`);
	}
	return pin;
}

function supportedPin(source) {
	const matches = [...source.matchAll(SUPPORTED)];
	if (matches.length !== 1) throw new Error("Expected exactly one SUPPORTED_OMP literal; review regression changes");
	return exactVersion(matches[0][1]);
}

export function currentPin(manifest, source) {
	const pin = packagePin(manifest);
	if (supportedPin(source) !== pin) throw new Error("SUPPORTED_OMP must match all four current exact pins before probing");
	return pin;
}

function orderedCompaction(version) {
	const [major, minor, patch] = exactVersion(version).split(".").map(Number);
	// v17.4.1 replaced strategy with methodOrder; soft maps to context-full with remote disabled.
	// https://github.com/can1357/oh-my-pi/releases/tag/v17.4.1
	// https://github.com/can1357/oh-my-pi/blob/v17.4.1/packages/coding-agent/src/session/compaction-methods.ts
	return major > 17 || (major === 17 && (minor > 4 || (minor === 4 && patch >= 1)));
}

// ADR-0723: package.json `overrides` hold every shared @oh-my-pi package at the pinned version so the classic
// terminal UI alias (`@oh-my-pi/pi-tui-classic`, an older pi-tui) runs on the same stack as omp instead of
// pulling a second copy. A candidate must move those overrides with the pins, or it would test a mixed stack.
export function retargetOverrides(manifest, target) {
	exactVersion(target);
	const names = Object.keys(manifest.overrides ?? {}).filter(name => name.startsWith("@oh-my-pi/"));
	if (names.length === 0) throw new Error("package.json has no @oh-my-pi overrides; review ADR-0723 before probing");
	for (const name of names) manifest.overrides[name] = target;
	return manifest;
}

export function migrateCandidateSource(source, current, target) {
	exactVersion(current);
	exactVersion(target);
	if (supportedPin(source) !== current) throw new Error("Candidate regression no longer matches the pre-install pin");
	const before = orderedCompaction(current) ? ORDERED : LEGACY;
	const after = orderedCompaction(target) ? ORDERED : LEGACY;
	const settings = source.match(COMPACTION_SETTING) ?? [];
	if (settings.length !== 1 || settings[0] !== before) {
		throw new Error("Unexpected compaction configuration; review upstream changes instead of weakening the regression");
	}
	return source
		.replace(`const SUPPORTED_OMP = "${current}";`, `const SUPPORTED_OMP = "${target}";`)
		.replace(before, after)
		.replace("context-full strategy", "portable text summarization");
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
	const [mode, current, target] = process.argv.slice(2);
	if (mode === "version") {
		console.log(exactVersion(current));
	} else if (mode === "overrides") {
		const manifest = retargetOverrides(JSON.parse(readFileSync("package.json", "utf8")), current);
		writeFileSync("package.json", `${JSON.stringify(manifest, null, 2)}\n`);
		console.log(`@oh-my-pi overrides moved to ${current}`);
	} else if (mode === "current" || mode === "migrate") {
		const manifest = JSON.parse(readFileSync("package.json", "utf8"));
		const source = readFileSync(REGRESSION, "utf8");
		if (mode === "current") {
			console.log(currentPin(manifest, source));
		} else {
			if (packagePin(manifest) !== exactVersion(target)) throw new Error("Installed candidate manifest pins do not match target");
			const migrated = migrateCandidateSource(source, current, target);
			currentPin(manifest, migrated);
			writeFileSync(REGRESSION, migrated);
			console.log(`Candidate regression migrated from ${current} to ${target}; all assertions retained`);
		}
	} else {
		throw new Error("Usage: node .github/scripts/omp-compat.mjs current | version VERSION | overrides TARGET | migrate CURRENT TARGET");
	}
}
