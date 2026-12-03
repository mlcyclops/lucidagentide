<!-- Copyright (c) 2026 TechLead 187 LLC; SPDX-License-Identifier: BUSL-1.1 -->
# Alert-only scheduling

Authored 2026-11-28. No price API account, provider contract or credentials were available during implementation. No API endpoint is bundled. MUST obtain current official documentation and an authorized source before creating an executable watch. Public HTML scraping, an undocumented product endpoint, a login cookie or a headless browser is not a browser-free API integration.

LUCID supports user-created agents and the Agents rail's `Schedule this Agent` UI. MUST inspect the available Agent Builder tool schema before creating an agent. MUST not invent `schedule_create`, a CLI cron command, a Keepa connector or a notification integration. The user chooses the actual supported schedule and alert destination. MUST verify the saved schedule, timezone, enabled state and next run before reporting success. MUST tell the user how to disable or remove the schedule from the Agents rail.

A complete specification includes product identity and allowed sellers, official source/documentation URL, secret reference (not value), price-field semantics, currency, shipping/tax treatment, maximum data age, threshold, cadence/timezone, cost/quota limits, expiry, deduplication state path and approved alert destination. MUST define missing-price, rate-limit, credential-expiry and stale-source behavior as unavailable. NEVER interpret missing data as a price of zero. MUST not claim delivered-cost savings without shipping/tax data.

MUST test an authorized source only through approved tools before enabling recurrence. MUST log observation time and source, not the secret or full raw response. MUST expire watches deliberately and avoid indefinite paid polling.
