<!-- Copyright (c) 2026 TechLead 187 LLC; SPDX-License-Identifier: BUSL-1.1 -->
# Amazon recovery boundary

Authored 2026-11-28. No Amazon policy or live account workflow was verified during implementation. MUST verify current official agent terms before any public automated research. A logged-in browser and a user request do not grant permission to impersonate the user or bypass retailer policy.

This package contains no relay extension, no `omp browser-relay install` dependency, no `R.checkoutPreview`, and no safe checkout API. NEVER invent those interfaces. LUCID's real browser tools are documented by their live schemas and `.agents/skills/jev-browser/SKILL.md`; they are not purchase-policy enforcement tools.

MUST give the user a precise manual recovery checklist. MUST compare model, color, size, quantity, seller and condition. MUST account for items already in the cart or reordered. MUST treat coupons, tax, shipping and delivery claims as unknown unless observed. MUST redact account names, addresses, order numbers and payment details before persistence. NEVER store raw account screenshots in the report tree.

Checkout observations MAY come from a redacted screenshot the user provides. MUST report observation time and distinguish listed price from an observed checkout estimate. No background browser task may proceed into checkout.
