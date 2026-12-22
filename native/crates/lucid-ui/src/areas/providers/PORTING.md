# Porting notes: providers area

Source: `desktop/renderer/` files `provider_*`, `model_*`, `local_*`, `role_*`, `relogin*`, `mcp_*`, and the parts of
`desktop/renderer/app.ts` that drive the Provider Hub (`#provHub`), the model picker, the Local Providers card and MCP
quick connect. Rows: `docs/parity/inventory.md` on `origin/parity/inventory` (PR #921).

Rows taken: 188 (127 whose Electron location is one of the files above, 61 more from SETTINGS and RUNTIME whose
function is provider, model, OAuth sign-in, local LLM or MCP UI). Triage of the candidates left to other areas
(vault, shell, settings, command palette, engine-side behavior) is in the PR1 body.

## Chain

### PR1 `port/ui-providers`: Provider Hub and re-login (this PR)

46 rows: RUNTIME-286, SETTINGS-001, SETTINGS-002, SETTINGS-009, SETTINGS-023, SETTINGS-027, SETTINGS-037, SETTINGS-060, SETTINGS-063, SETTINGS-064, SETTINGS-066, SETTINGS-067, SETTINGS-096, SETTINGS-097, SETTINGS-266, SETTINGS-269, SETTINGS-540, SETTINGS-544, SETTINGS-545, SETTINGS-548, SETTINGS-549, SETTINGS-550, SETTINGS-551, SETTINGS-552, SETTINGS-553, SETTINGS-554, SETTINGS-555, SETTINGS-556, SETTINGS-557, SETTINGS-558, SETTINGS-562, SETTINGS-053, SETTINGS-055, SETTINGS-061, SETTINGS-080, SETTINGS-081, SETTINGS-082, SETTINGS-083, SETTINGS-084, SETTINGS-085, SETTINGS-087, SETTINGS-088, SETTINGS-089, SETTINGS-090, SETTINGS-091, SETTINGS-092.

### PR2 `port/ui-providers-picker`: model picker, families, favorites

31 rows: RUNTIME-283, RUNTIME-308, RUNTIME-393, RUNTIME-395, RUNTIME-396, SETTINGS-094, SETTINGS-410, SETTINGS-411, SETTINGS-518, SETTINGS-520, SETTINGS-521, SETTINGS-522, SETTINGS-523, SETTINGS-524, SETTINGS-525, SETTINGS-526, SETTINGS-527, SETTINGS-528, SETTINGS-529, SETTINGS-530, SETTINGS-532, SETTINGS-533, SETTINGS-534, SETTINGS-535, SETTINGS-536, SETTINGS-537, SETTINGS-538, SETTINGS-539, SETTINGS-541, SETTINGS-542, SETTINGS-546.

### PR3 `port/ui-providers-local`: Local Providers card, presets, endpoint mailbox

61 rows: CHAT-145, RUNTIME-333, SETTINGS-268, SETTINGS-431, SETTINGS-435, SETTINGS-436, SETTINGS-437, SETTINGS-438, SETTINGS-439, SETTINGS-440, SETTINGS-441, SETTINGS-443, SETTINGS-445, SETTINGS-447, SETTINGS-449, SETTINGS-450, SETTINGS-451, SETTINGS-452, SETTINGS-453, SETTINGS-455, SETTINGS-456, SETTINGS-457, SETTINGS-458, SETTINGS-459, SETTINGS-460, SETTINGS-461, SETTINGS-462, SETTINGS-463, SETTINGS-464, SETTINGS-465, SETTINGS-466, SETTINGS-467, SETTINGS-468, SETTINGS-469, SETTINGS-470, SETTINGS-471, SETTINGS-472, SETTINGS-473, SETTINGS-474, SETTINGS-475, SETTINGS-476, SETTINGS-477, SETTINGS-478, SETTINGS-479, SETTINGS-481, SETTINGS-482, SETTINGS-487, SETTINGS-488, SETTINGS-489, SETTINGS-490, SETTINGS-491, SETTINGS-492, SETTINGS-493, SETTINGS-494, SETTINGS-495, SETTINGS-496, SETTINGS-497, SETTINGS-499, SETTINGS-559, SETTINGS-560, SETTINGS-561.

### PR4 `port/ui-providers-mcp`: MCP quick connect catalog and connectors

49 rows: SETTINGS-274, SETTINGS-275, SETTINGS-276, SETTINGS-277, SETTINGS-278, SETTINGS-279, SETTINGS-280, SETTINGS-282, SETTINGS-283, SETTINGS-284, SETTINGS-285, SETTINGS-286, SETTINGS-287, SETTINGS-288, SETTINGS-289, SETTINGS-290, SETTINGS-291, SETTINGS-292, SETTINGS-293, SETTINGS-294, SETTINGS-295, SETTINGS-296, SETTINGS-297, SETTINGS-298, SETTINGS-299, SETTINGS-300, SETTINGS-301, SETTINGS-302, SETTINGS-303, SETTINGS-304, SETTINGS-305, SETTINGS-306, SETTINGS-307, SETTINGS-308, SETTINGS-309, SETTINGS-310, SETTINGS-311, SETTINGS-312, SETTINGS-313, SETTINGS-314, SETTINGS-315, SETTINGS-316, SETTINGS-317, SETTINGS-318, SETTINGS-319, SETTINGS-320, SETTINGS-321, SETTINGS-412, SETTINGS-413.

### PR5 `port/ui-providers-roles`: role glyphs

1 rows: FLEET-703.

## Notes

- `lucid-ui` has no JSON dependency. `json.rs` is a small private reader and writer for engine replies and request
  bodies. Replace it with `serde_json` once the integration lead adds it to `lucid-ui`'s Cargo.toml.
- The area shows what the engine decided (sign-in state, gating, `signInCopy`); it never stores a credential. A key
  typed into a tile is posted to `/api/auth/key` and the field is cleared.

## Quirks kept

- `relogin_copy` with zero targets still builds "Log in to  again" (empty list), as relogin.ts does.
- `upgradedFrom` of "" counts as absent (JS truthiness), so no update sentence.
- The hub's Esc closes the open tile only; in app.ts Esc closes the whole hub modal. Here the hub is the area, not a modal (brief).
- Reveal toasts "Type ACKNOWLEDGE" when the text does not match, though the button is disabled then, as app.ts.

## Deliberate differences

- No onboarding header ("New here?" guided setup), quota notice or "Local & self-hosted" section: out of PR1 scope.
- No P-ACCT.1 accounts: `tile_badge` takes `n_accounts`, the UI passes 0, so "N accounts" badges never show yet.
- The tile accordion shows only OAuth Connect / Log out and the primary key (Save, Clear); extra provider fields, device-code and risk-gated sign-in (Antigravity) are not ported. Connect posts `{oauthId}` without `acceptRisk`.
- After Connect the hub refetches `/api/auth` once when the reply lands; app.ts also polls (`pollOauthThenRefresh`).
- Badge: plain "CONNECTED" with no check icon (the font has no U+2714); chevron is ASCII ">" / "v".
- A failed GET of `/api/thirdparty-ack` sets the gate locked silently; only a failed Reveal / Re-lock POST toasts (app.ts reads both as `!!null`, false).
- OAuth Connect opens the reply's `url` only through the `externalHttpUrl` rule (http/https, a host, no user info); anything else shows the no-url toast with the broker's first 160 chars of `output`.
