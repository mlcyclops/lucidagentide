// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The control crosswalk of the Security brief (port of `harness/brief/compliance.ts`): each security-relevant item
//! mapped by keyword to NIST SP 800-171 / 800-53 families and DISA STIG CCIs, as a markdown section, an eMASS-aligned
//! POA&M CSV and a STIG Viewer checklist. A draft for an analyst, not a control assessment; every output says so.

use std::fmt;
use std::sync::LazyLock;

use lucid_session::util::js_trim;
use lucid_workspace::repo_activity::{EngineeringUpdate, UpdateItem};
use regex::Regex;

use super::{capitalized, pattern, scrub_codes, without_lead_code};

/// What became of the weakness an item is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_enums, reason = "the five TS dispositions")]
pub enum Disposition {
    /// Shipped, and worded as a fix.
    Fixed,
    /// Shipped.
    Improved,
    /// A risk worded as a regression.
    Regressed,
    /// Tech debt or another risk.
    OpenFinding,
    /// Ahead.
    Planned,
}

impl fmt::Display for Disposition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Fixed => "Fixed",
            Self::Improved => "Improved",
            Self::Regressed => "Regressed",
            Self::OpenFinding => "Open finding",
            Self::Planned => "Planned",
        })
    }
}

/// One item with the controls it touches.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a plain record")]
pub struct ComplianceRow<'a> {
    /// The item.
    pub item: &'a UpdateItem,
    /// The section it came from, as a reader names it.
    pub section: &'static str,
    /// What became of it.
    pub disposition: Disposition,
    /// The security areas the keywords named, `; ` between them.
    pub area: String,
    /// NIST SP 800-171 requirements.
    pub nist800171: Vec<&'static str>,
    /// NIST SP 800-53 controls.
    pub nist80053: Vec<&'static str>,
    /// Representative DISA STIG CCIs.
    pub ccis: Vec<&'static str>,
}

/// A TypeScript keyword list (`/.../i`, ASCII) as a pattern for [`haystack`]: `\b` is ASCII, and `.` is one UTF-16
/// unit that ends no line.
pub(super) fn keywords(words: &str) -> Regex {
    pattern(
        &words
            .replace(r"\b", r"(?-u:\b)")
            .replace('.', r"[^\n\r\x{2028}\x{2029}\x{10000}-\x{10FFFF}]"),
    )
}

/// Title, detail and source in ASCII lowercase: what the keyword lists are matched against.
pub(super) fn haystack(it: &UpdateItem) -> String {
    let mut hay = format!(
        "{} {} {}",
        it.title,
        it.detail.as_deref().unwrap_or_default(),
        it.source
    );
    hay.make_ascii_lowercase();
    hay
}

struct Family {
    words: Regex,
    area: &'static str,
    nist800171: &'static [&'static str],
    nist80053: &'static [&'static str],
    ccis: &'static [&'static str],
}

fn family(
    words: &str,
    area: &'static str,
    nist800171: &'static [&'static str],
    nist80053: &'static [&'static str],
    ccis: &'static [&'static str],
) -> Family {
    Family {
        words: keywords(words),
        area,
        nist800171,
        nist80053,
        ccis,
    }
}

/// Keyword to control family. An item can match several; matches add up.
static FAMILIES: LazyLock<[Family; 10]> = LazyLock::new(|| {
    [
        family(
            r"encrypt|crypto|\bvault\b|fips|at.rest|cipher|\baes\b|key.?store|safestorage",
            "Cryptographic protection / data at rest",
            &["3.13.11", "3.13.16"],
            &["SC-13", "SC-28"],
            &["CCI-002450", "CCI-002475", "CCI-001199"],
        ),
        family(
            r"credential|secret|password|api.?key|\btoken\b|authenticator|rotation",
            "Authenticator & credential management",
            &["3.5.2", "3.5.10"],
            &["IA-5"],
            &["CCI-000196", "CCI-000197", "CCI-002367"],
        ),
        family(
            r"permission|approval|rbac|least.privilege|access.control|authoriz|\bgate\b|elicitation",
            "Access enforcement / least privilege",
            &["3.1.1", "3.1.5"],
            &["AC-3", "AC-6"],
            &["CCI-000213", "CCI-002165"],
        ),
        family(
            r"audit|logging|\blog\b|ocsf|provenance|\bevent\b|traceab|showback",
            "Audit & accountability",
            &["3.3.1", "3.3.2"],
            &["AU-2", "AU-3", "AU-12"],
            &["CCI-000130", "CCI-000169", "CCI-000172"],
        ),
        family(
            r"network|egress|whitelist|firewall|boundary|\bdns\b|proxy|allow.?list",
            "Boundary protection / information flow",
            &["3.13.1", "3.1.3"],
            &["SC-7", "AC-4"],
            &["CCI-001097", "CCI-001414", "CCI-000366"],
        ),
        family(
            r"inject|scanner|quarantin|malicious|saniti|unicode|homoglyph|validat|untrusted|prompt.?inject",
            "Malicious-code & input validation",
            &["3.14.2", "3.14.6", "3.13.13"],
            &["SI-3", "SI-4", "SI-10"],
            &["CCI-001240", "CCI-002656", "CCI-001310"],
        ),
        family(
            r"isolat|sandbox|blast.?radius|fail.?closed|in.?process|contain(?:ment)?",
            "Process isolation / boundary",
            &["3.13.3", "3.13.4"],
            &["SC-7", "SC-39"],
            &["CCI-001084", "CCI-002530"],
        ),
        family(
            r"\bcui\b|sovereign|data.?boundary|classif|air.?gap|offline",
            "CUI handling & transmission",
            &["3.8.3", "3.1.3", "3.13.8"],
            &["MP-6", "SC-8"],
            &["CCI-002420", "CCI-001199"],
        ),
        family(
            r"session|trust.?label|attribut|identity|authenticat|\blogin\b|oauth",
            "Identification & authentication",
            &["3.5.1", "3.5.2"],
            &["IA-2"],
            &["CCI-000764", "CCI-000766"],
        ),
        family(
            r"vulnerab|codeql|\bcve\b|patch|hardening|toctou|\brace\b|flaw",
            "Flaw remediation",
            &["3.14.1"],
            &["SI-2", "RA-5"],
            &["CCI-001227", "CCI-002617"],
        ),
    ]
});

/// The families' values, each once, in the order met.
fn merged(hits: &[&Family], of: fn(&Family) -> &'static [&'static str]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for &value in hits.iter().flat_map(|&f| of(f)) {
        if !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
enum Origin {
    Risks,
    Debt,
    Shipped,
    Decisions,
    Dependencies,
}

fn disposition(from: Origin, it: &UpdateItem) -> Disposition {
    let text = format!("{} {}", it.title, it.detail.as_deref().unwrap_or_default()).to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| text.contains(w));
    match from {
        Origin::Shipped
            if says(&[
                "fix", "resolv", "patch", "remediat", "close", "codeql", "vuln", "harden",
            ]) =>
        {
            Disposition::Fixed
        }
        Origin::Shipped => Disposition::Improved,
        Origin::Risks if says(&["regress", "broke", "reintroduc"]) => Disposition::Regressed,
        Origin::Risks | Origin::Debt => Disposition::OpenFinding,
        Origin::Decisions | Origin::Dependencies => Disposition::Planned,
    }
}

/// The crosswalk's rows: the items that map to a control, risks first.
pub fn build_compliance_rows(u: &EngineeringUpdate) -> Vec<ComplianceRow<'_>> {
    [
        (Origin::Risks, "Risks", &u.risks),
        (Origin::Debt, "Tech debt", &u.tech_debt),
        (Origin::Shipped, "Recently shipped", &u.recently_shipped),
        (
            Origin::Decisions,
            "Upcoming decisions",
            &u.upcoming_decisions,
        ),
        (
            Origin::Dependencies,
            "Dependencies",
            &u.load_bearing_dependencies,
        ),
    ]
    .into_iter()
    .flat_map(|(from, section, items)| items.iter().map(move |it| (from, section, it)))
    .filter_map(|(from, section, item)| {
        let hay = haystack(item);
        let hits: Vec<&Family> = FAMILIES.iter().filter(|f| f.words.is_match(&hay)).collect();
        if hits.is_empty() {
            return None;
        }
        let areas: Vec<&str> = hits.iter().map(|f| f.area).collect();
        Some(ComplianceRow {
            item,
            section,
            disposition: disposition(from, item),
            area: areas.join("; "),
            nist800171: merged(&hits, |f| f.nist800171),
            nist80053: merged(&hits, |f| f.nist80053),
            ccis: merged(&hits, |f| f.ccis),
        })
    })
    .collect()
}

/// A title as the brief shows it: no codes, a capital first.
fn plain_title(title: &str) -> String {
    let t = scrub_codes(&without_lead_code(title));
    if t.is_empty() {
        js_trim(title).to_owned()
    } else {
        capitalized(&t)
    }
}

const DISCLAIMER: &str = "DRAFT crosswalk - generated from the change log by keyword. The control/CCI selections are the standard families each area touches and MUST be validated by a security analyst against the applicable RMF baseline and current STIG/CCI list before use in an assessment or eMASS.";

/// The markdown section the Security brief ends with: the affected controls and a rollup by disposition.
pub fn render_compliance_section(u: &EngineeringUpdate) -> String {
    let rows = build_compliance_rows(u);
    let mut out = vec![
        "## Compliance impact (NIST SP 800-171 / 800-53 \u{b7} DISA STIG CCIs)".to_owned(),
        String::new(),
        format!("_{DISCLAIMER}_"),
        String::new(),
    ];
    if rows.is_empty() {
        out.push("_No security-relevant changes mapped to a control this cycle._".to_owned());
        out.push(String::new());
        return out.join("\n");
    }
    out.push("| Change | Disposition | 800-171 | 800-53 | STIG CCIs |".to_owned());
    out.push("|---|---|---|---|---|".to_owned());
    for r in &rows {
        // Backslashes first: a title ending in one would otherwise escape the cell's delimiter.
        let title = plain_title(&r.item.title)
            .replace('\\', "\\\\")
            .replace('|', "\\|");
        out.push(format!(
            "| {title} | {} | {} | {} | {} |",
            r.disposition,
            r.nist800171.join(", "),
            r.nist80053.join(", "),
            r.ccis.join(", ")
        ));
    }
    out.push(String::new());
    let by = |d| rows.iter().filter(|r| r.disposition == d).count();
    out.push(format!(
        "**Rollup:** {} fixed \u{b7} {} improved \u{b7} {} regressed \u{b7} {} open \u{b7} {} planned.",
        by(Disposition::Fixed),
        by(Disposition::Improved),
        by(Disposition::Regressed),
        by(Disposition::OpenFinding),
        by(Disposition::Planned)
    ));
    out.push(String::new());
    out.push("_Export a POA&M (eMASS-aligned CSV) from the Reports panel to track the open items to closure._".to_owned());
    out.push(String::new());
    out.join("\n")
}

/// The columns of the eMASS POA&M import template, in its order.
const POAM_HEADERS: [&str; 22] = [
    "Control Vulnerability Description",
    "Security Control Number (NC/NA controls only)",
    "Office/Org",
    "Security Checks",
    "Resources Required",
    "Scheduled Completion Date",
    "Milestone with Completion Dates",
    "Milestone Changes",
    "Source Identifying Vulnerability",
    "Status",
    "Comments",
    "Raw Severity Value",
    "Devices Affected",
    "Mitigations",
    "Severity",
    "Relevance of Threat",
    "Likelihood",
    "Impact",
    "Impact Description",
    "Residual Risk Level",
    "Recommendations",
    "Resulting Residual Risk after Proposed Mitigations",
];

fn csv_line<'a>(cells: impl IntoIterator<Item = &'a str>) -> String {
    let cells: Vec<String> = cells
        .into_iter()
        .map(|c| {
            format!(
                "\"{}\"",
                c.replace('"', "\"\"")
                    .replace("\r\n", " ")
                    .replace('\n', " ")
            )
        })
        .collect();
    cells.join(",")
}

const fn is_done(d: Disposition) -> bool {
    matches!(d, Disposition::Fixed | Disposition::Improved)
}

const fn is_open(d: Disposition) -> bool {
    matches!(d, Disposition::Regressed | Disposition::OpenFinding)
}

/// The eMASS-aligned POA&M CSV of the control-mapped items; `label` names the system.
pub fn render_poam_csv(u: &EngineeringUpdate, label: &str) -> String {
    let mut lines = vec![csv_line(POAM_HEADERS)];
    for r in build_compliance_rows(u) {
        let detail = r.item.detail.as_deref().unwrap_or_default();
        let dash = if detail.is_empty() { "" } else { " - " };
        let description = format!("{}{dash}{detail}", r.item.title);
        let controls = r.nist80053.join(" ");
        let ccis = r.ccis.join(" ");
        let source = format!("{label} change log ({})", r.item.source);
        let comments = format!("{} \u{b7} {}", r.disposition, r.area);
        // eMASS statuses: Completed, Ongoing, Risk Accepted, Not Applicable.
        let status = if is_done(r.disposition) {
            "Completed"
        } else {
            "Ongoing"
        };
        // An open or regressed weakness starts at CAT II; the analyst adjusts.
        let severity = if is_open(r.disposition) {
            "CAT II"
        } else {
            "CAT III"
        };
        lines.push(csv_line([
            description.as_str(),
            &controls,
            "Engineering",
            &ccis,
            "TBD",
            "",
            "",
            "",
            &source,
            status,
            &comments,
            "",
            "",
            detail,
            severity,
            "",
            "",
            "",
            "",
            "",
            "Validate control/CCI mapping against the current baseline; verify implementation and evidence.",
            "",
        ]));
    }
    lines.join("\r\n")
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn stig_data(attribute: &str, data: &str) -> String {
    format!(
        "<STIG_DATA><VULN_ATTRIBUTE>{attribute}</VULN_ATTRIBUTE><ATTRIBUTE_DATA>{}</ATTRIBUTE_DATA></STIG_DATA>",
        xml_escape(data)
    )
}

fn si_data(name: &str, data: &str) -> String {
    format!(
        "<SI_DATA><SID_NAME>{name}</SID_NAME><SID_DATA>{}</SID_DATA></SI_DATA>",
        xml_escape(data)
    )
}

/// The `n`th `<VULN>` of the checklist, from 1.
fn vuln(n: usize, r: &ComplianceRow<'_>, asset: &str) -> String {
    let number = format!("V-{n:06}");
    let detail = r.item.detail.as_deref().unwrap_or_default();
    let title = plain_title(&r.item.title);
    let severity = if is_open(r.disposition) {
        "medium"
    } else {
        "low"
    };
    let status = match r.disposition {
        Disposition::Fixed | Disposition::Improved => "NotAFinding",
        Disposition::Planned => "Not_Reviewed",
        Disposition::Regressed | Disposition::OpenFinding => "Open",
    };
    let discuss = format!(
        "{}. Affected controls: {} (NIST SP 800-171: {}). DRAFT crosswalk generated from the change log - validate against the applicable baseline + current CCI list.",
        r.disposition,
        r.nist80053.join(", "),
        r.nist800171.join(", ")
    );
    let check = format!("Verify the implementation and evidence for: {title}. {detail}");
    let mut data = [
        ("Vuln_Num", number.as_str()),
        ("Severity", severity),
        ("Group_Title", &r.area),
        ("Rule_ID", &format!("SV-{n:06}r1_rule")),
        ("Rule_Ver", &format!("LUCID-{number}")),
        ("Rule_Title", &title),
        ("Vuln_Discuss", &discuss),
        ("Check_Content", js_trim(&check)),
        (
            "Fix_Text",
            "Validate the control/CCI mapping against the baseline, then implement or remediate as required and attach evidence.",
        ),
        ("STIGRef", &format!("{asset} change crosswalk (DRAFT)")),
        ("Security_Override_Guidance", ""),
    ]
    .into_iter()
    .map(|(attribute, value)| stig_data(attribute, value))
    .collect::<String>();
    data.extend(r.ccis.iter().map(|c| stig_data("CCI_REF", c)));
    let finding = format!(
        "{} ({}). Source: {}. {detail}",
        r.disposition, r.section, r.item.source
    );
    format!(
        "<VULN>{data}<STATUS>{status}</STATUS><FINDING_DETAILS>{}</FINDING_DETAILS><COMMENTS>DRAFT crosswalk - analyst must validate control/CCI selection before use.</COMMENTS><SEVERITY_OVERRIDE></SEVERITY_OVERRIDE><SEVERITY_JUSTIFICATION></SEVERITY_JUSTIFICATION></VULN>",
        xml_escape(js_trim(&finding))
    )
}

/// The crosswalk as a `.ckl` STIG Viewer opens; `asset` names the host or system. Its rule ids are made up
/// (`LUCID-V-n`): a draft for review, not a benchmark scan.
pub fn render_ckl(u: &EngineeringUpdate, asset: &str) -> String {
    let vulns: String = build_compliance_rows(u)
        .iter()
        .zip(1..)
        .map(|(r, n)| vuln(n, r, asset))
        .collect();
    let info: String = [
        ("version", "1"),
        ("classification", "UNCLASSIFIED"),
        ("stigid", &format!("{asset}_Crosswalk")),
        (
            "description",
            "DRAFT NIST 800-171/800-53 + STIG CCI crosswalk generated from the LucidAgentIDE change log. Not a published benchmark - for analyst validation.",
        ),
        ("filename", &format!("{asset}-crosswalk.ckl")),
        ("releaseinfo", "Draft - generated"),
        ("title", &format!("{asset} Change Crosswalk (DRAFT)")),
        ("uuid", "00000000-0000-0000-0000-000000000000"),
        ("notice", "terms-of-use"),
        ("source", "LucidAgentIDE"),
    ]
    .into_iter()
    .map(|(name, value)| si_data(name, value))
    .collect();
    let asset = xml_escape(asset);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!--DISA STIG Viewer :: draft crosswalk-->\n<CHECKLIST><ASSET><ROLE>None</ROLE><ASSET_TYPE>Computing</ASSET_TYPE><HOST_NAME>{asset}</HOST_NAME><HOST_IP></HOST_IP><HOST_MAC></HOST_MAC><HOST_FQDN></HOST_FQDN><TARGET_COMMENT>DRAFT crosswalk - validate before use</TARGET_COMMENT><TECH_AREA></TECH_AREA><TARGET_KEY></TARGET_KEY><WEB_OR_DATABASE>false</WEB_OR_DATABASE><WEB_DB_SITE></WEB_DB_SITE><WEB_DB_INSTANCE></WEB_DB_INSTANCE></ASSET><STIGS><iSTIG><STIG_INFO>{info}</STIG_INFO>{vulns}</iSTIG></STIGS></CHECKLIST>"
    )
}
