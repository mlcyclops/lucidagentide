# notes: sandbox_control

TS tests: 16. Rust tests: 16.

| TS test | Rust test |
|---|---|
| the_switch_exists_only_on_windows_with_the_helper_bundled | ts_sandbox_control_the_switch_exists_only_on_windows_with_the_helper_bundled |
| managed_require_isolation_wins_over_the_user_s_off_in_the_view_and_at_spawn | ts_sandbox_control_managed_require_isolation_wins_over_the_user_s_off_in_the_view_and_at_spawn |
| off_never_needs_admin_policy_refuses_it_with_a_sentence_the_panel_can_show | ts_sandbox_control_off_never_needs_admin_policy_refuses_it_with_a_sentence_the_panel_can_show |
| on_registers_the_loopback_exemption_first_only_when_it_is_missing | ts_sandbox_control_on_registers_the_loopback_exemption_first_only_when_it_is_missing |
| remove_from_windows_only_once_the_user_turned_it_off_never_against_policy | ts_sandbox_control_remove_from_windows_only_once_the_user_turned_it_off_never_against_policy |
| refusegrantpath_allows_a_normal_folder_and_refuses_the_too_broad_or_pointless_picks | ts_sandbox_control_refusegrantpath_allows_a_normal_folder_and_refuses_the_too_broad_or_pointless_picks |
| refusegrantpath_refuses_the_data_root_a_folder_holding_it_and_a_folder_inside_it_a_sibling_is_fine | ts_sandbox_control_refusegrantpath_refuses_the_data_root_a_folder_holding_it_and_a_folder_inside_it_a_sibling_is_fine |
| a_contained_start_is_refused_when_its_workspace_or_another_granted_folder_would_reach_the_data_root | ts_sandbox_control_a_contained_start_is_refused_when_its_workspace_or_another_granted_folder_would_reach_the_data_root |
| runtimefolderview_lists_the_workspace_the_agent_s_state_and_the_runtime_without_the_temp_dir | ts_sandbox_control_runtimefolderview_lists_the_workspace_the_agent_s_state_and_the_runtime_without_the_temp_dir |
| allowuseroff_false_locks_the_switch_like_require_isolation_off_is_refused_and_not_honored | ts_sandbox_control_allowuseroff_false_locks_the_switch_like_require_isolation_off_is_refused_and_not_honored |
| lockuserfolders_refuses_user_folder_adds_unlocked_and_available_allows_them | ts_sandbox_control_lockuserfolders_refuses_user_folder_adds_unlocked_and_available_allows_them |
| expandpolicypath_expands_var_case_insensitively_and_and_refuses_an_unset_variable | ts_sandbox_control_expandpolicypath_expands_var_case_insensitively_and_and_refuses_an_unset_variable |
| policyfolderplan_bounded_like_user_picks_missing_folders_skipped_rw_wins_over_rx_every_skip_explained | ts_sandbox_control_policyfolderplan_bounded_like_user_picks_missing_folders_skipped_rw_wins_over_rx_every_skip_explained |
| runtimefolderview_labels_the_policy_folders_as_your_organization_s | ts_sandbox_control_runtimefolderview_labels_the_policy_folders_as_your_organization_s |
| gpo_values_parse_into_security_sandbox_and_either_knob_keeps_the_switch_on | ts_sandbox_control_gpo_values_parse_into_security_sandbox_and_either_knob_keeps_the_switch_on |
| a_policy_file_can_override_one_sandbox_knob_without_wiping_the_registry_s_others | ts_sandbox_control_a_policy_file_can_override_one_sandbox_knob_without_wiping_the_registry_s_others |

## API choices (ambiguity)
- `SandboxWindowsMode { Auto, Off }` (as_str/FromStr), Copy.
- `SandboxControlInput { platform: String, helper_bundled: bool, mode: Option<SandboxWindowsMode>, policy_requires_isolation: bool, registered: bool, folders_locked: Option<bool>, mxc: Option<MxcView> }` (Clone; struct-update syntax used).
- `MxcView { staged: bool, tier: Option<String>, prep_needed: Vec<String>, loopback_needed: bool, source: Option<String>, reason: Option<String>, boot_task: Option<bool> }`.
- `SandboxControlView { available, user_off, policy_locked, registered, folders_locked: bool, mxc: Option<MxcView> }` (PartialEq, Debug).
- `mxc_host_prep_steps(&SandboxControlView) -> Option<MxcHostPrepSteps { system_drive, null_device, loopback, boot_task }>`.
- `user_turned_sandbox_off(Option<SandboxWindowsMode>, bool) -> bool`.
- `ModeRequest { Off, Auto, Unregister }` by value; `plan_mode_change(ModeRequest, &SandboxControlView) -> ModeAction { SetOff, SetOn { register_first: bool }, Unregister, Refuse { reason: String } }` (PartialEq, Debug).
- `refuse_grant_path(&str, home: &str, data_root: Option<&str>) -> Option<String>`.
- `data_root_refusal(workspace: &str, grant_rw: &[String], grant_rx: &[String], data_root: Option<&str>) -> Option<String>`.
- `refuse_user_folder_add(&SandboxControlView) -> Option<String>`.
- `expand_policy_path(raw: &str, env: &[(String, Option<String>)], home: &str) -> Option<String>`: env as ordered pairs because later duplicate lowercase keys win (insertion order observable).
- `policy_folder_plan(PolicyFolderPlanInput<'a> { read: Vec<String>, read_write: Vec<String>, env: Vec<(String, Option<String>)>, home: String, data_root: Option<String>, is_dir: &'a dyn Fn(&str) -> bool }) -> PolicyFolderPlan { grant_rx, grant_rw: Vec<String>, skipped: Vec<SkippedEntry { entry, why: String }> }`.
- `runtime_folder_view(RuntimeFolderViewInput { workspace, grant_rx, grant_rw, tmp_dir, policy: Option<PolicyFolderPlan> }) -> Vec<RuntimeFolderView { path, mode: FolderMode { Rx, Rw } (as_str "rx"/"rw"), why }>`.
- "allowUserOff=false" test: managedSandboxLocksOn(...) replaced by its value `true`.

## Differential JSON shapes (diff/cases_sandbox_control.ts)
TS camelCase keys throughout; undefined -> null (optional keys may appear as null or be absent: treat absent == null).
- sandboxControlView: input `{platform, helperBundled, mode: "auto"|"off"|null, policyRequiresIsolation, registered, foldersLocked?, mxc?: {staged, tier?, prepNeeded[], loopbackNeeded, source?, reason?, bootTask?}}`; output `{available, userOff, policyLocked, registered, foldersLocked, mxc?}` (mxc key absent when input had none).
- mxcHostPrepSteps: input = view; output `{systemDrive, nullDevice, loopback, bootTask}|null`.
- userTurnedSandboxOff: input `{mode: string|null, policyRequiresIsolation}`; includes invalid mode strings ("OFF", "", "off ", "ö") which TS returns false: Rust harness should map an unparsable mode to None.
- planModeChange: input `{req: {mode: "off"|"auto"|"unregister"}, view}`; output `{action: "set-off"|"set-on"|"unregister"|"refuse", registerFirst?: bool, reason?: string}`.
- refuseGrantPath: input `{path, home, dataRoot: string|null}`; output string|null.
- dataRootRefusal: input `{workspace, grantRw: string[], grantRx: string[], dataRoot: string|null}`; output string|null. Note `dataRoot: ""` is falsy in TS (no data root) and the message interpolates dataRoot verbatim.
- refuseUserFolderAdd: input = view; output string|null.
- expandPolicyPath: input `{raw, env: [key, value|null][], home}`; output string|null. Empty-string env value counts as unset.
- policyFolderPlan: input `{read[], readWrite[], env: [key, value][], home, dataRoot: string|null, existing: string[]}`; isDir(p) = existing contains p.toLowerCase(); output `{grantRx[], grantRw[], skipped: {entry, why}[]}`.
- runtimeFolderView: input `{workspace, grantRx[], grantRw[], tmpDir, policy?: {grantRx[], grantRw[], skipped[]}}`; output `{path, mode: "rx"|"rw", why}[]`.
