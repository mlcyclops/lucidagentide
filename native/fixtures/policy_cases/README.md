# Shared policy cases

`network.json` is a byte-identical copy of `desktop/fixtures/policy_cases/network.json` at commit
d107cf160c80ba38b1988cea72b0b92f2c2368c7 (blob 5ab0a6ee0329fb2f5237f31dba83d48f76d1a12c), kept until that file is on
this branch. `cargo test -p lucid-policy` fails when both exist and differ; remove this copy once the shared file is
here and point `crates/lucid-policy/tests/network_cases.rs` at it.

- `cases`: one decision each (url, whitelist, egress store, managed lists, context; verdict and layer).
- `hosts`: target to host, or null for no host.
- `stored_files`: the text of a store file (null: missing), what loading it gives, and whether
  `https://example.org/` asks when the other store file is `other`.
- `quiet`: everyday targets that do not ask with the default settings.
