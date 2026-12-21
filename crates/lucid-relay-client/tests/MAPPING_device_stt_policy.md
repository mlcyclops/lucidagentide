# device_stt_policy mapping

Source: desktop/collab/device_stt_policy.test.ts (27 tests) -> tests/ts_device_stt_policy.rs (27 tests).
`message(d)` reads the one string field of each `SttDecision` variant.

Differential (diff/device_stt_policy.ts): isStrict 4 (the whole domain), decideSttMode 640 (every posture x
supported x provable x status, plus 14 reasons for the unsupported branch: none, empty, blanks, known tokens,
prose, padded prose, tab, unicode, wrong case).

TS oddity: `UNSUPPORTED_COPY[cap.reason]` with reason "toString"/"constructor" returns an inherited function, so
`reason` becomes a function, not a sentence. Excluded from the differential; the port should use the generic copy.
