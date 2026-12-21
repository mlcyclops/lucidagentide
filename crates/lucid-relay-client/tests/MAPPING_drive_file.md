# drive_file mapping

Source: desktop/collab/drive_file.test.ts (10 tests) -> tests/ts_drive_file.rs (10 tests).
The TS mock `FetchLike` is a `support::Fetch` that records each `HttpRequest`. `rejects.toThrow(/403/)` ->
`unwrap_err().to_string().contains("403")`.

Gap: `shareRelayFile` defaults `role` to "writer"; Rust has no default argument, so the test passes
`ShareRole::Writer` explicitly.

Differential (diff/drive_file.ts): scripted replies (status/body or a fetch rejection) replayed through `Fetch`;
both the result (value or error message) and every recorded request (method, url, sorted headers, body) are
compared. The random multipart boundary is scrubbed to `<BOUNDARY>` on both sides. A GET without a TS `method`
is recorded as "GET". Cases: findRelayFile 15, createRelayFile 11, readRelayFile 10, updateRelayFile 10,
shareRelayFile 10, ensureRelayFile 11.
