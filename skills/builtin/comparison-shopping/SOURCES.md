<!-- Copyright (c) 2026 TechLead 187 LLC; SPDX-License-Identifier: BUSL-1.1 -->
# Comparison Shopping sources, v1.0.0

Original first-party implementation by TechLead 187 LLC, authored 2026-11-28. Licensed BUSL-1.1 under the repository license. No upstream file was copied. No MIT license or Nick authorship is claimed.

## Deviation from ADR-0702

The proposed `E:/AI APPS/001-DEFAULT/comparison-shopping-skills` upstream package was unavailable after the implementing task's search. Its advertised bytes, scripts, version, MIT license and hashes could not be verified. This tree is an original implementation of the four requested skill names and shared guardrails, not a byte-identical vendor import or an upstream v1.0.1. ADR-0702 requires a superseding correction to its vendor/provenance, relay helper and selective plugin-ignore claims.

| Skill | Authorship / resources |
| --- | --- |
| `comparison-report` | Original SKILL.md, JSON contract/example, self-contained HTML template, generator and lint/link/open/runtime scripts |
| `cross-retailer-compare` | Original SKILL.md and dated retailer research reference; no copied retailer adapter |
| `amazon-cart-recovery` | Original SKILL.md and dated manual-recovery reference; no account mutation or checkout automation |
| `price-watch-schedule` | Original SKILL.md and dated source/scheduling reference; no invented API or notification service |

All source/resources carry first-party SPDX BUSL-1.1 notices. Illustrative JSON is not live retailer research. No live terms, stock or prices were verified during implementation.

## Native integration

The install exposes four independently selectable source roots through omp 18.21 `skills.customDirectories`. Each outer `<name>/` contains one inner `<name>/SKILL.md` plus that skill's resources. Native custom-directory scanning does not enable `includeSelf`, so a leaf SKILL.md directory alone is not a discovery root. The overlay uses native read-only effective Settings, preserving global/project/provider custom roots and ignored entries, including `.omp/settings.json`. Disabling a built-in omits only its outer source root, never its raw name in `ignoredSkills`, so a user's same-name skill survives. The Skills directory still lists all four immutable, trusted Built-in rows. Changes require an idle master and refresh its discovery; already-running fleet lanes must be respawned to pick up settings.

omp's native collision resolver gives custom directories precedence over provider skills; differing provider copies remain accessible under a namespace. User custom roots retain their original ordering and precede the install root. `ignoredSkills` and `disabledExtensions` filter raw names before collision resolution, so they cannot selectively remove only the namespaced plugin copy. The integration deliberately preserves native aliases and user configuration rather than disabling an entire marketplace plugin or pretending an unsupported selective ignore works.

## Manual install for the current beta

The downloadable ZIP uses the same singleton-source layout. For each skill, copy the inner directory containing `SKILL.md` and its resources, not the outer discovery root, into `~/.omp/agent/skills/<name>/`. For example, copy `comparison-report/comparison-report/` to `~/.omp/agent/skills/comparison-report/`. Keep scripts, references and assets alongside its SKILL.md. The next release discovers signed built-in resources in place; it does not copy them into the user's home. No bundled shell script requires network access.

## Security and verification

Every shipped file is scanned by the Unicode sidecar in the narrow build regression test. Scanner absence, malformed output or any finding fails the test. Runtime trust assumes signed immutable installation resources, like engine source. Prompts do not enforce click-level purchase policy: checkout automation is deliberately absent. Safe report generation escapes data, validates costs/URLs, embeds CSS, forbids scripts/network resources through CSP, and labels unknown costs. The link checker is syntax-only, rejects flags and performs no network requests. Live research uses approved native tools, not a standalone fetch helper.
