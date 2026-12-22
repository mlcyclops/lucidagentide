# SECURITY rows not filmed

Reasons: A = engine/background behavior, nothing on screen in the QA engine. B = needs managed policy or build flavor the QA engine lacks. C = Windows or macOS only. D = needs the Electron shell (OS notifications, admin window, title bar). E = needs live data the scripted fake agent cannot produce. F = first-run dialog, cleared off camera by the harness. G = bell hidden while nothing is open.

- A: SECURITY-002 to 004, 007, 033, 036, 042, 044, 046 to 051, 058 to 061, 066, 075, 118, 121 to 124, 130, 132, 134 to 137, 146 to 149, 151 to 153, 157, 164, 178 to 179, 181 to 190, 198, 226 to 236, 242
- B: SECURITY-001, 008 to 032, 043, 052 to 057, 062 to 074, 104, 114, 131, 133, 257 (managed config, CUI lockdown, egress dialog needs a real browser tool call)
- C: SECURITY-005, 006, 094, 101 to 103, 105 to 113, 116, 117, 120
- D: SECURITY-158 to 161, 191 to 197, 222, 249
- E: SECURITY-039, 040 (dialog for a compound command offers only allow once, rest of turn, block), 099, 127, 129, 138 to 145, 150, 154 to 156, 162, 163, 172 to 175, 209 to 225, 245 to 247, 267, 268, 270, 271
- F: SECURITY-254 to 256, 258 to 265
- G: SECURITY-165 to 171, 176, 177, 180, 199 variants in browser view
- SECURITY-240, 241 (SIEM accordion): Logs panel reached after enabling Developer mode, but the "Security event export (SIEM)" accordion is absent in the QA engine (d.audit not served). Entry SECURITY-SIEM-LOGS tried twice and was dropped.
- SECURITY-115, 117 to 119 grants lists: no saved grants in QA engine.
