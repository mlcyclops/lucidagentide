# cli_forwarder mapping

Source: desktop/cli_forwarder.test.ts (4 tests) -> tests/ts_cli_forwarder.rs (4 tests). `mkdtempSync` is a unique
dir under `std::env::temp_dir()`.

Differential (diff/cli_forwarder.ts): FORWARDER_MARKER 1, forwarderScript 10, forwarderAction 16,
installCliForwarder 11. Install cases are scenarios (exe present, existing file, `Microsoft` as a file, `lucid.cmd`
as a dir) replayed in a fresh temp dir on both sides; the root path is written as `<ROOT>` in the fixture.
The two failure scenarios assume a non-root user (root ignores nothing here, but a dir-as-file still fails).
