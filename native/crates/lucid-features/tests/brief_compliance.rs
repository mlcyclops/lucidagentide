// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! `harness/brief/compliance.test.ts`, ported: the control crosswalk, the POA&M CSV and the CKL checklist.

use lucid_features::brief::compliance::{
    Disposition, build_compliance_rows, render_ckl, render_compliance_section, render_poam_csv,
};
use lucid_workspace::repo_activity::{EngineeringUpdate, UpdateItem};
use regex::Regex;

fn item(title: &str, detail: &str, source: &str) -> UpdateItem {
    UpdateItem {
        title: title.to_owned(),
        detail: Some(detail.to_owned()),
        source: source.to_owned(),
    }
}

fn sample() -> EngineeringUpdate {
    let mut u = EngineeringUpdate::default();
    "TestRepo".clone_into(&mut u.label);
    u.recently_shipped = vec![
        item(
            "Network whitelist + credential vault",
            "encrypted credential store with rotation",
            "PROGRESS.md",
        ),
        item("Marketing site copy", "new landing page", "PROGRESS.md"),
    ];
    u.tech_debt = vec![item(
        "OCSF audit export deferred",
        "audit logging pipeline not wired",
        "ADR-0069",
    )];
    u.upcoming_decisions = vec![item(
        "Fix prompt-injection scanner gap",
        "unicode homoglyph edge case",
        "ADR-0080",
    )];
    u.risks = vec![item(
        "Egress boundary regressed",
        "a network egress path bypassed the whitelist",
        "AAR",
    )];
    u
}

#[test]
fn maps_only_security_relevant_items() {
    let u = sample();
    let rows = build_compliance_rows(&u);
    assert_eq!(rows.len(), 4);
    assert!(!rows.iter().any(|r| r.item.title.contains("Marketing")));
}

#[test]
fn credential_vault_maps_to_ia5_and_sc28_with_800_171_and_ccis() {
    let u = sample();
    let rows = build_compliance_rows(&u);
    let vault = rows
        .iter()
        .find(|r| r.item.title.contains("vault"))
        .unwrap();
    assert!(vault.nist80053.contains(&"IA-5") && vault.nist80053.contains(&"SC-28"));
    assert_eq!(vault.nist800171.first(), Some(&"3.13.11"));
    let cci = Regex::new("^CCI-[0-9]{6}$").unwrap();
    assert!(vault.ccis.iter().all(|c| cci.is_match(c)));
}

#[test]
fn disposition_follows_the_source_section_and_wording() {
    let u = sample();
    let rows = build_compliance_rows(&u);
    let of = |part: &str| {
        rows.iter()
            .find(|r| r.item.title.contains(part))
            .unwrap()
            .disposition
    };
    assert_eq!(of("regressed"), Disposition::Regressed);
    assert_eq!(of("vault"), Disposition::Improved);
    assert_eq!(of("audit export"), Disposition::OpenFinding);
    assert_eq!(of("scanner"), Disposition::Planned);
}

#[test]
fn markdown_section_has_the_draft_disclaimer_a_table_and_a_rollup() {
    let md = render_compliance_section(&sample());
    assert!(md.contains("Compliance impact"));
    assert!(md.to_lowercase().contains("draft"));
    assert!(md.contains("| Change | Disposition |"));
    assert!(md.contains("**Rollup:**"));
}

#[test]
fn table_cells_escape_backslashes_and_pipes() {
    let mut u = EngineeringUpdate::default();
    "TestRepo".clone_into(&mut u.label);
    u.recently_shipped = vec![item(
        r"Harden credential vault path C:\keys | tokens",
        "x",
        "PROGRESS.md",
    )];
    let md = render_compliance_section(&u);
    assert!(md.contains(r"C:\\keys"));
    assert!(md.contains(r"\| tokens"));
}

#[test]
fn poam_csv_has_the_emass_headers_and_one_row_per_item() {
    let u = sample();
    let csv = render_poam_csv(&u, "TestRepo");
    let lines: Vec<&str> = csv.split("\r\n").collect();
    for header in [
        "Control Vulnerability Description",
        "Security Control Number (NC/NA controls only)",
        "Milestone with Completion Dates",
    ] {
        assert!(lines[0].contains(header), "{header}");
    }
    assert_eq!(lines.len(), build_compliance_rows(&u).len() + 1);
    assert!(lines[1].starts_with('"'));
    assert!(csv.contains("\"Completed\""));
    assert!(csv.contains("\"Ongoing\""));
}

#[test]
fn ckl_has_one_vuln_per_item_with_ccis_and_statuses() {
    let u = sample();
    let rows = build_compliance_rows(&u).len();
    let ckl = render_ckl(&u, "TestRepo");
    assert!(ckl.starts_with("<?xml version=\"1.0\""));
    assert!(ckl.contains("<CHECKLIST>") && ckl.contains("</CHECKLIST>"));
    assert_eq!(ckl.matches("<VULN>").count(), rows);
    assert_eq!(ckl.matches("</VULN>").count(), rows);
    let cci = Regex::new("<VULN_ATTRIBUTE>CCI_REF</VULN_ATTRIBUTE><ATTRIBUTE_DATA>CCI-[0-9]{6}<")
        .unwrap();
    assert!(cci.is_match(&ckl));
    assert!(ckl.contains("<STATUS>Open</STATUS>"));
    assert!(ckl.contains("<STATUS>NotAFinding</STATUS>"));
    assert!(ckl.contains("HOST_NAME>TestRepo"));
}

#[test]
fn an_empty_update_gives_an_empty_section_and_a_header_only_csv() {
    let mut u = EngineeringUpdate::default();
    "x".clone_into(&mut u.label);
    assert!(render_compliance_section(&u).contains("No security-relevant changes"));
    assert_eq!(render_poam_csv(&u, "x").split("\r\n").count(), 1);
}
