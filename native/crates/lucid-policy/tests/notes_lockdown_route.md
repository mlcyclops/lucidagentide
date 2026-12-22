# notes: lockdown_route

TS tests: 28. Rust tests: 28 (all mapped).

| TS test | Rust test |
|---|---|
| only_enabled_and_enclave_attested_providers_count_a_garbled_attestation_never_does (see desktop/lockdown_route.test.ts) | ts_lockdown_route_only_enabled_and_enclave_attested_providers_count_a_garbled_attestation_never_does |
| under_the_org_managed_lock_a_user_attestation_never_widens_it_no_enclave_providers_no_enclave_hosts (see desktop/lockdown_route.test.ts) | ts_lockdown_route_under_the_org_managed_lock_a_user_attestation_never_widens_it_no_enclave_providers_no_enclave_hosts |
| asksage_gov_route_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_asksage_gov_route_allowed |
| asksage_rag_route_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_asksage_rag_route_allowed |
| enabled_enclave_local_provider_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_enabled_enclave_local_provider_allowed |
| non_enclave_local_provider_loopback_ollama_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_non_enclave_local_provider_loopback_ollama_refused |
| disabled_enclave_provider_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_disabled_enclave_provider_refused |
| direct_cloud_anthropic_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_direct_cloud_anthropic_refused |
| direct_cloud_openai_codex_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_direct_cloud_openai_codex_refused |
| local_id_that_merely_contains_asksage_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_local_id_that_merely_contains_asksage_refused |
| bare_id_with_no_provider_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_bare_id_with_no_provider_refused |
| empty_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_empty_refused |
| with_no_enclave_providers_declared_only_asksage_passes (see desktop/lockdown_route.test.ts) | ts_lockdown_route_with_no_enclave_providers_declared_only_asksage_passes |
| turning_lockdown_off_is_always_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_turning_lockdown_off_is_always_allowed |
| on_with_asksage_configured_is_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_on_with_asksage_configured_is_allowed |
| on_with_no_asksage_but_an_enabled_enclave_provider_is_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_on_with_no_asksage_but_an_enabled_enclave_provider_is_allowed |
| on_with_neither_only_a_plain_local_box_or_a_disabled_enclave_box_is_refused_naming_both_options (see desktop/lockdown_route.test.ts) | ts_lockdown_route_on_with_neither_only_a_plain_local_box_or_a_disabled_enclave_box_is_refused_naming_both_options |
| under_the_org_managed_lock_an_enclave_provider_does_not_satisfy_the_guard_only_asksage_does (see desktop/lockdown_route.test.ts) | ts_lockdown_route_under_the_org_managed_lock_an_enclave_provider_does_not_satisfy_the_guard_only_asksage_does |
| lock_off_every_engine_passes_cloud_included (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_off_every_engine_passes_cloud_included |
| lock_on_elevenlabs_tts_openai_tts_and_elevenlabs_stt_are_refused_with_a_specific_reason (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_elevenlabs_tts_openai_tts_and_elevenlabs_stt_are_refused_with_a_specific_reason |
| lock_on_elevenlabs_music_is_refused_and_names_the_prompt_lock_off_it_passes_kg7 (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_elevenlabs_music_is_refused_and_names_the_prompt_lock_off_it_passes_kg7 |
| lock_on_loopback_whisper_kokoro_and_an_enclave_host_dots_tts_still_work (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_loopback_whisper_kokoro_and_an_enclave_host_dots_tts_still_work |
| lock_on_whistle_runs_in_process_with_no_url_at_all_so_it_is_allowed_by_construction_adr_0432 (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_whistle_runs_in_process_with_no_url_at_all_so_it_is_allowed_by_construction_adr_0432 |
| lock_on_a_local_engine_pointed_at_a_public_host_or_an_unknown_engine_is_refused_fail_closed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_a_local_engine_pointed_at_a_public_host_or_an_unknown_engine_is_refused_fail_closed |
| under_the_org_managed_lock_only_loopback_is_exempt_the_enclave_host_is_not (see desktop/lockdown_route.test.ts) | ts_lockdown_route_under_the_org_managed_lock_only_loopback_is_exempt_the_enclave_host_is_not |
| loopback_and_enabled_enclave_hosts_are_not_public_egress (see desktop/lockdown_route.test.ts) | ts_lockdown_route_loopback_and_enabled_enclave_hosts_are_not_public_egress |
| public_hosts_a_disabled_enclave_host_a_non_enclave_lan_host_and_non_url_targets_stay_blocked (see desktop/lockdown_route.test.ts) | ts_lockdown_route_public_hosts_a_disabled_enclave_host_a_non_enclave_lan_host_and_non_url_targets_stay_blocked |
| google_ai_ultra_models_are_neither_asksage_routed_nor_enclave_served (see desktop/lockdown_route.test.ts) | ts_lockdown_route_google_ai_ultra_models_are_neither_asksage_routed_nor_enclave_served |

Truth-table loop (10 generated tests) maps one Rust test per row; `with no enclave providers` is the 11th test of that describe.

## API choices (ambiguity)
- `EnclaveProviderRef { omp_provider: String, enabled: bool, enclave: Option<bool>, base_url: Option<String> }`.
- Garbled attestation test (`enclave: "true"` string) is not representable in Rust; translated as `enclave: None` (not literally true).
- `enclave_provider_set(Option<&[EnclaveProviderRef]>, managed_locked: bool)` and `enclave_host_set(same)` return one concrete set type (HashSet or BTreeSet<String>); tests use `.len()`, `.iter()`, `&Default::default()` for an empty set. Order: single element only, so not asserted.
- `is_lockdown_routable(&str, &Set) -> bool`; `is_asksage_routed(&str) -> bool`.
- `lockdown_toggle_decision(LockdownToggleInput { enable, asksage_configured, providers: Option<Vec<EnclaveProviderRef>>, managed_locked }) -> LockdownToggleDecision { ok: bool, reason: Option<String> }` (PartialEq, Debug).
- `http_host(Option<&str>) -> Option<String>`; `is_loopback_host(&str) -> bool`; `lockdown_egress_exempt(Option<&str>, &Set) -> bool`.
- `VoiceKind { Tts, Stt, Music }` (as_str "tts"/"stt"/"music"); `lockdown_voice_verdict(locked: bool, kind: VoiceKind, engine: &str, url: Option<&str>, &Set) -> VoiceVerdict { allowed: bool, reason: String }` (PartialEq, Debug).
- TS regex `/ElevenLabs.*not CUI-authorized/` -> ordered substring check.
- Constants LOCKDOWN_LABEL etc.: not referenced by tests.

## Differential JSON shapes (diff/cases_lockdown_route.ts)
- isAsksageRouted: input string; output bool.
- enclaveProviderSet / enclaveHostSet: input `{providers: EnclaveProviderRef[]|null (TS camelCase keys ompProvider, enabled, enclave?, baseUrl?), managedLocked: bool}`; output string[] in TS insertion order.
- isLockdownRoutable: input `{value: string, enclaveProviders: string[]}`; output bool.
- lockdownToggleDecision: input `{enable, asksageConfigured, providers: EnclaveProviderRef[]|null, managedLocked}`; output `{ok: bool, reason: string|null}`.
- httpHost: input string|null; output string|null. Uses WHATWG URL semantics (punycode IDN, `HTTPS://` normalization, userinfo, IPv6 compression `[FE80::1]` -> `fe80::1`): Rust impl must match these cases.
- isLoopbackHost: input string; output bool.
- lockdownEgressExempt: input `{target: string|null, enclaveHosts: string[]}`; output bool.
- lockdownVoiceVerdict: input `{locked, kind: "tts"|"stt"|"music", engine: string, url: string|null, enclaveHosts: string[]}`; output `{allowed: bool, reason: string}`. Engine name truncated to 40 UTF-16 units in reason (case includes non-ASCII).
