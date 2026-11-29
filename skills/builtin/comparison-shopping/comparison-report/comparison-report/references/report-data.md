<!-- Copyright (c) 2026 TechLead 187 LLC; SPDX-License-Identifier: BUSL-1.1 -->
# Report input contract, v1.0.0

Required top-level fields: `title`, `summary`, `recommendation` (nonempty text), `checkedAt` (ISO timestamp with timezone), `currency` (three uppercase letters), `illustrative` (boolean), `offers` (1 to 100 objects), `caveats` (text array).

Every offer requires nonempty text fields `product`, `retailer`, `seller`, `variant`, `availability`, `returns`, `notes`; a credential-free HTTP(S) source `url`; integer `quantity` from 1 to 1000; and `price`, `shipping`, `tax`, each a nonnegative number or null for unknown. Missing costs fail validation. Shipping and tax are offer-level, not per unit. Total = unit price times quantity plus shipping plus tax. A single unknown component means unknown total. Prices are not rounded before arithmetic. The lowest-known-total card compares individual offers, not a cart or product-equivalence claim.

MUST group exact model/variant matches in the recommendation. MUST identify marketplace seller, quantity, condition, pack size, membership requirements, shipping region, returns and capture time in notes/caveats. MUST distinguish listed price, estimated cost, user-observed checkout cost and unavailable data. MUST avoid personal data. MUST use American English and hyphens rather than em dashes.

The generator escapes every text and attribute value, restricts source links to HTTP(S), and produces a script-free single file with embedded CSS, a restrictive CSP, no fonts/images/remote dependencies and print/mobile layouts. The linter is a narrow output check, not a sanitizer for arbitrary HTML. Always generate through the template.

`example-data.json` is clearly marked fictional and non-live. Reserved example-domain links are illustrations, not sourced offers.
