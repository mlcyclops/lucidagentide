// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Quick connect" MCP catalog (`desktop/renderer/mcp_catalog.ts`, P-SETUX.1, ADR-0616): the
//! community table of vendor-published remote MCP servers, the official-domain check, the match
//! against configured servers, and the validation of an org's managed list. Pure, no drawing.

use serde_json::Value;

/// A catalog category (`McpCatalogCategory`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum McpCategory {
    /// Cloud.
    Cloud,
    /// Developer tools.
    Developer,
    /// Productivity.
    Productivity,
    /// Email and calendar.
    Email,
    /// Business apps.
    Saas,
    /// Social media.
    Social,
    /// Design and web.
    Design,
    /// Data and AI.
    Data,
    /// Payments.
    Payments,
}

impl McpCategory {
    /// Every category in `MCP_CATEGORY_LABEL` order.
    pub const ALL: [Self; 9] = [
        Self::Cloud,
        Self::Developer,
        Self::Productivity,
        Self::Email,
        Self::Saas,
        Self::Social,
        Self::Design,
        Self::Data,
        Self::Payments,
    ];

    /// The wire slug, e.g. `"developer"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cloud => "cloud",
            Self::Developer => "developer",
            Self::Productivity => "productivity",
            Self::Email => "email",
            Self::Saas => "saas",
            Self::Social => "social",
            Self::Design => "design",
            Self::Data => "data",
            Self::Payments => "payments",
        }
    }

    /// The chip and badge label (`MCP_CATEGORY_LABEL`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Cloud => "Cloud",
            Self::Developer => "Developer tools",
            Self::Productivity => "Productivity",
            Self::Email => "Email and calendar",
            Self::Saas => "Business apps",
            Self::Social => "Social media",
            Self::Design => "Design and web",
            Self::Data => "Data and AI",
            Self::Payments => "Payments",
        }
    }

    /// The category of a slug; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == s)
    }
}

/// How a server signs in (`McpCatalogAuth`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum McpAuth {
    /// OAuth sign-in (omp's `/mcp reauth`).
    Oauth,
    /// A pasted bearer token.
    Token,
    /// No sign-in.
    None,
}

impl McpAuth {
    /// The wire slug.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Oauth => "oauth",
            Self::Token => "token",
            Self::None => "none",
        }
    }

    /// The tile badge.
    pub fn badge(self) -> &'static str {
        match self {
            Self::Oauth => "OAuth sign-in",
            Self::Token => "Token",
            Self::None => "No sign-in",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        [Self::Oauth, Self::Token, Self::None]
            .into_iter()
            .find(|a| a.as_str() == s)
    }
}

/// The MCP transport; the only two the LUCID MCP store speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum McpTransport {
    /// Streamable HTTP.
    Http,
    /// Legacy SSE.
    Sse,
}

impl McpTransport {
    /// The wire slug.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Sse => "sse",
        }
    }
}

/// Where an entry came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum McpSource {
    /// [`community_catalog`].
    Community,
    /// The managed policy list ([`normalize_org_catalog`]).
    Org,
}

impl McpSource {
    /// The wire slug.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Community => "community",
            Self::Org => "org",
        }
    }
}

/// One Quick connect entry (`McpCatalogEntry`).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct McpCatalogEntry {
    /// Stable slug.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Legal or brand owner.
    pub vendor: String,
    /// Category.
    pub category: McpCategory,
    /// Remote endpoint.
    pub url: String,
    /// Transport.
    pub transport: McpTransport,
    /// Sign-in kind.
    pub auth: McpAuth,
    /// The vendor's own page publishing the endpoint.
    pub docs_url: String,
    /// Registrable domains the vendor owns.
    pub official_domains: Vec<String>,
    /// ISO date checked, or "".
    pub verified_on: String,
    /// One short sentence.
    pub note: Option<String>,
    /// Where it came from.
    pub source: McpSource,
}

/// The toast body of an OAuth connect (`MCP_OAUTH_HINT`).
pub const MCP_OAUTH_HINT: &str = "To sign in to an OAuth server, type /mcp reauth followed by the server name in chat; omp opens the vendor's sign-in page in your browser.";

const VERIFIED: &str = "2026-11-20";
const META_NOTE: &str =
    "Meta signs in only the clients it lists; other clients need a Meta app ID.";
const GOOGLE_WORKSPACE_NOTE: &str = "Developer Preview: join Google's preview program and create your own Google Cloud OAuth client.";

/// A community row: id, name, vendor, category, url, auth, docs url, official domains, note.
/// Every community entry is `http`.
type Seed = (
    &'static str,
    &'static str,
    &'static str,
    McpCategory,
    &'static str,
    McpAuth,
    &'static str,
    &'static [&'static str],
    Option<&'static str>,
);

use McpAuth as A;
use McpCategory as C;

const SEED: &[Seed] = &[
    (
        "aws-knowledge",
        "AWS Knowledge",
        "Amazon Web Services, Inc.",
        C::Cloud,
        "https://knowledge-mcp.global.api.aws",
        A::None,
        "https://awslabs.github.io/mcp/servers/aws-knowledge-mcp-server",
        &["api.aws", "awslabs.github.io"],
        Some("AWS docs, API references and guidance; no AWS account needed."),
    ),
    (
        "microsoft-learn",
        "Microsoft Learn",
        "Microsoft Corporation",
        C::Cloud,
        "https://learn.microsoft.com/api/mcp",
        A::None,
        "https://learn.microsoft.com/en-us/training/support/mcp",
        &["microsoft.com"],
        Some("Microsoft and Azure documentation; no sign-in required."),
    ),
    (
        "google-bigquery",
        "Google BigQuery",
        "Google LLC",
        C::Cloud,
        "https://bigquery.googleapis.com/mcp",
        A::Token,
        "https://docs.cloud.google.com/mcp/configure-mcp-ai-application",
        &["google.com", "googleapis.com"],
        Some("Uses a Google Cloud access token, which expires and must be refreshed."),
    ),
    (
        "cloudflare",
        "Cloudflare",
        "Cloudflare, Inc.",
        C::Cloud,
        "https://mcp.cloudflare.com/mcp",
        A::Oauth,
        "https://developers.cloudflare.com/agents/model-context-protocol/mcp-servers-for-cloudflare/",
        &["cloudflare.com"],
        Some("The whole Cloudflare API; a Cloudflare API token also works."),
    ),
    (
        "vercel",
        "Vercel",
        "Vercel Inc.",
        C::Cloud,
        "https://mcp.vercel.com",
        A::Oauth,
        "https://vercel.com/docs/mcp/vercel-mcp",
        &["vercel.com"],
        Some("Projects, deployments, logs and Vercel docs."),
    ),
    (
        "netlify",
        "Netlify",
        "Netlify, Inc.",
        C::Cloud,
        "https://mcp.netlify.com/mcp",
        A::Oauth,
        "https://docs.netlify.com/build/build-with-ai/netlify-mcp-server/",
        &["netlify.com"],
        Some("Create, build and deploy Netlify sites."),
    ),
    (
        "supabase",
        "Supabase",
        "Supabase, Inc.",
        C::Data,
        "https://mcp.supabase.com/mcp",
        A::Oauth,
        "https://supabase.com/docs/guides/getting-started/mcp",
        &["supabase.com"],
        Some("A Supabase personal access token also works."),
    ),
    (
        "huggingface",
        "Hugging Face",
        "Hugging Face, Inc.",
        C::Data,
        "https://huggingface.co/mcp",
        A::Token,
        "https://huggingface.co/docs/hub/hf-mcp-server",
        &["huggingface.co"],
        Some("Your Hugging Face MCP settings page shows the token and tools to use."),
    ),
    (
        "github",
        "GitHub",
        "GitHub, Inc.",
        C::Developer,
        "https://api.githubcopilot.com/mcp/",
        A::Token,
        "https://docs.github.com/en/copilot/how-tos/copilot-in-your-ide/customize-copilot/extend-copilot-with-tools-and-context/set-up-the-github-mcp-server",
        &["github.com", "githubcopilot.com"],
        Some(
            "Paste a GitHub personal access token; GitHub OAuth works only in clients GitHub approves.",
        ),
    ),
    (
        "gitlab",
        "GitLab",
        "GitLab Inc.",
        C::Developer,
        "https://gitlab.com/api/v4/mcp",
        A::Oauth,
        "https://docs.gitlab.com/user/gitlab_duo/model_context_protocol/mcp_server/",
        &["gitlab.com"],
        Some("Self-managed GitLab uses /api/v4/mcp on your own host."),
    ),
    (
        "linear",
        "Linear",
        "Linear Orbit, Inc.",
        C::Developer,
        "https://mcp.linear.app/mcp",
        A::Oauth,
        "https://linear.app/docs/mcp",
        &["linear.app"],
        Some("A Linear API key also works as the token."),
    ),
    (
        "sentry",
        "Sentry",
        "Functional Software, Inc. (Sentry)",
        C::Developer,
        "https://mcp.sentry.dev/mcp",
        A::Oauth,
        "https://docs.sentry.io/product/sentry-mcp/",
        &["sentry.dev", "sentry.io"],
        Some("Append /<org>/<project> to scope it to one project."),
    ),
    (
        "atlassian",
        "Atlassian (Jira, Confluence)",
        "Atlassian Corporation",
        C::Productivity,
        "https://mcp.atlassian.com/v2/mcp",
        A::Oauth,
        "https://support.atlassian.com/atlassian-rovo-mcp-server/docs/getting-started-with-the-atlassian-remote-mcp-server/",
        &["atlassian.com"],
        None,
    ),
    (
        "notion",
        "Notion",
        "Notion Labs, Inc.",
        C::Productivity,
        "https://mcp.notion.com/mcp",
        A::Oauth,
        "https://developers.notion.com/docs/get-started-with-mcp",
        &["notion.com"],
        Some("Business and Enterprise owners can issue an MCP token instead."),
    ),
    (
        "asana",
        "Asana",
        "Asana, Inc.",
        C::Productivity,
        "https://mcp.asana.com/v2/mcp",
        A::Oauth,
        "https://developers.asana.com/docs/using-asanas-mcp-server",
        &["asana.com"],
        None,
    ),
    (
        "gmail",
        "Gmail",
        "Google LLC",
        C::Email,
        "https://gmailmcp.googleapis.com/mcp/v1",
        A::Oauth,
        "https://developers.google.com/workspace/gmail/api/guides/configure-mcp-server",
        &["google.com", "googleapis.com"],
        Some(GOOGLE_WORKSPACE_NOTE),
    ),
    (
        "google-calendar",
        "Google Calendar",
        "Google LLC",
        C::Email,
        "https://calendarmcp.googleapis.com/mcp/v1",
        A::Oauth,
        "https://developers.google.com/workspace/calendar/api/guides/configure-mcp-server",
        &["google.com", "googleapis.com"],
        Some(GOOGLE_WORKSPACE_NOTE),
    ),
    (
        "microsoft-365",
        "Microsoft 365 (Outlook mail, calendar)",
        "Microsoft Corporation",
        C::Email,
        "https://workiq.svc.cloud.microsoft/mcp",
        A::Oauth,
        "https://learn.microsoft.com/en-us/microsoft-365/copilot/extensibility/work-iq/mcp/quickstart/github-copilot-cli",
        &["microsoft.com", "cloud.microsoft"],
        Some(
            "Work IQ MCP: work or school accounts only, and a tenant admin must enable Work IQ first.",
        ),
    ),
    (
        "fastmail",
        "Fastmail",
        "Fastmail Pty Ltd",
        C::Email,
        "https://api.fastmail.com/mcp",
        A::Oauth,
        "https://www.fastmail.help/hc/en-us/articles/15869557281295-Connecting-AI-tools-via-Fastmail-s-MCP-server",
        &["fastmail.com", "fastmail.help"],
        Some("Mail, contacts and calendars; pick read, write or send access at sign-in."),
    ),
    (
        "superhuman-mail",
        "Superhuman Mail",
        "Superhuman Platform Inc.",
        C::Email,
        "https://mcp.mail.superhuman.com/mcp",
        A::Oauth,
        "https://help.superhuman.com/hc/en-us/articles/46005696690317-Superhuman-Mail-MCP-Server",
        &["superhuman.com"],
        Some("Business plan or higher; covers the Gmail and Outlook inboxes on your seat."),
    ),
    (
        "nylas",
        "Nylas (email, calendar, contacts)",
        "Nylas, Inc.",
        C::Email,
        "https://mcp.us.nylas.com",
        A::Oauth,
        "https://developer.nylas.com/docs/dev-guide/mcp/",
        &["nylas.com"],
        Some("EU data uses https://mcp.eu.nylas.com; a Nylas API key also works as the token."),
    ),
    (
        "calendly",
        "Calendly",
        "Calendly LLC",
        C::Email,
        "https://mcp.calendly.com",
        A::Oauth,
        "https://developer.calendly.com/calendly-mcp-server",
        &["calendly.com"],
        Some("OAuth sign-in only; Calendly personal access tokens are not accepted."),
    ),
    (
        "cal-com",
        "Cal.com",
        "Cal.com, Inc.",
        C::Email,
        "https://mcp.cal.com/mcp",
        A::Oauth,
        "https://cal.com/docs/mcp-server",
        &["cal.com"],
        Some("Add ?toolsets=bookings,availability to the URL to limit the tools."),
    ),
    (
        "intercom",
        "Intercom",
        "Intercom, Inc.",
        C::Saas,
        "https://mcp.intercom.com/mcp",
        A::Oauth,
        "https://developers.intercom.com/docs/guides/mcp",
        &["intercom.com"],
        Some("EU workspaces use https://mcp.eu.intercom.com/mcp instead."),
    ),
    (
        "stripe",
        "Stripe",
        "Stripe, Inc.",
        C::Payments,
        "https://mcp.stripe.com",
        A::Oauth,
        "https://docs.stripe.com/mcp",
        &["stripe.com"],
        Some("A Stripe agent API key also works as the token."),
    ),
    (
        "paypal",
        "PayPal",
        "PayPal, Inc.",
        C::Payments,
        "https://mcp.paypal.com/http",
        A::Token,
        "https://developer.paypal.com/tools/mcp-server/",
        &["paypal.com"],
        Some("Uses a PayPal access token; the sandbox is https://mcp.sandbox.paypal.com/http."),
    ),
    (
        "square",
        "Square",
        "Block, Inc.",
        C::Payments,
        "https://mcp.squareup.com/mcp",
        A::Oauth,
        "https://developer.squareup.com/docs/mcp",
        &["squareup.com"],
        None,
    ),
    (
        "figma",
        "Figma",
        "Figma, Inc.",
        C::Design,
        "https://mcp.figma.com/mcp",
        A::Oauth,
        "https://developers.figma.com/docs/figma-mcp-server/remote-server-installation/",
        &["figma.com"],
        Some("Figma signs in only the clients on its supported list."),
    ),
    (
        "webflow",
        "Webflow",
        "Webflow, Inc.",
        C::Design,
        "https://mcp.webflow.com/mcp",
        A::Oauth,
        "https://developers.webflow.com/mcp/v1.0.0/reference/getting-started",
        &["webflow.com"],
        None,
    ),
    (
        "wix",
        "Wix",
        "Wix.com Ltd.",
        C::Design,
        "https://mcp.wix.com/mcp",
        A::Oauth,
        "https://dev.wix.com/docs/sdk/articles/use-the-wix-mcp/about-the-wix-mcp",
        &["wix.com"],
        None,
    ),
    (
        "x",
        "X",
        "X Corp.",
        C::Social,
        "https://api.x.com/mcp",
        A::Token,
        "https://docs.x.com/tools/mcp",
        &["x.com"],
        Some("An app-only Bearer token gives read-only access."),
    ),
    (
        "meta-ads",
        "Meta Ads (Facebook, Instagram)",
        "Meta Platforms, Inc.",
        C::Social,
        "https://mcp.facebook.com/ads",
        A::Oauth,
        "https://developers.facebook.com/documentation/ads-commerce/ads-ai-connectors/ads-mcp-server/ads-mcp-server-overview",
        &["facebook.com"],
        Some(META_NOTE),
    ),
    (
        "whatsapp-business",
        "WhatsApp Business",
        "Meta Platforms, Inc.",
        C::Social,
        "https://mcp.facebook.com/whatsapp_business_tools",
        A::Oauth,
        "https://developers.facebook.com/documentation/mcp/whatsapp-business-tools-mcp",
        &["facebook.com"],
        Some(META_NOTE),
    ),
    (
        "buffer",
        "Buffer",
        "Buffer, Inc.",
        C::Social,
        "https://mcp.buffer.com/mcp",
        A::Oauth,
        "https://developers.buffer.com/guides/integrations/mcp.html",
        &["buffer.com"],
        Some("Schedule and manage posts across your connected social channels."),
    ),
];

/// The community catalog (`MCP_COMMUNITY_CATALOG`), in table order.
pub fn community_catalog() -> Vec<McpCatalogEntry> {
    SEED.iter()
        .map(
            |&(id, name, vendor, category, url, auth, docs, domains, note)| McpCatalogEntry {
                id: id.to_owned(),
                name: name.to_owned(),
                vendor: vendor.to_owned(),
                category,
                url: url.to_owned(),
                transport: McpTransport::Http,
                auth,
                docs_url: docs.to_owned(),
                official_domains: domains.iter().map(|d| (*d).to_owned()).collect(),
                verified_on: VERIFIED.to_owned(),
                note: note.map(str::to_owned),
                source: McpSource::Community,
            },
        )
        .collect()
}

/// The parts of a URL the catalog compares: lowercased scheme (no colon), lowercased host with
/// the default port dropped, path, query, and whether user info was present.
struct Parsed {
    scheme: String,
    host: String,
    hostname: String,
    path: String,
    query: String,
    creds: bool,
}

/// A small WHATWG-shaped parse of `scheme://authority/path?query#fragment`.
/// ponytail: http(s) style URLs only; IDNA, percent-decoded hosts and non-special schemes come
/// back `None` (the TS `URL` would accept some of them). A real URL crate is the upgrade path.
fn parse_url(raw: &str) -> Option<Parsed> {
    let s = raw.trim_matches(|c: char| c <= ' ');
    let (scheme, rest) = s.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    let first = scheme.chars().next()?;
    if !first.is_ascii_alphabetic()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return None;
    }
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let rest: String = rest
        .chars()
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    let rest = rest.trim_start_matches(['/', '\\']);
    let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (creds, hostport) = match authority.rsplit_once('@') {
        Some((userinfo, hp)) => (userinfo.chars().any(|c| c != ':'), hp),
        None => (false, authority),
    };
    let (host, port) = if hostport.starts_with('[') {
        let close = hostport.find(']')?;
        let (h, after) = hostport.split_at(close + 1);
        match after {
            "" => (h, None),
            a => (h, Some(a.strip_prefix(':')?)),
        }
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        }
    };
    let bracketed = host.starts_with('[');
    let bad = |c: char| {
        c.is_ascii_control()
            || if bracketed {
                !(c.is_ascii_hexdigit() || "[]:.".contains(c))
            } else {
                " #%/:<>?@[\\]^|".contains(c)
            }
    };
    if host.is_empty() || !host.is_ascii() || host.chars().any(bad) {
        return None;
    }
    let hostname = host.to_ascii_lowercase();
    let mut host = hostname.clone();
    if let Some(p) = port.filter(|p| !p.is_empty()) {
        let n: u32 = p
            .parse()
            .ok()
            .filter(|_| p.bytes().all(|b| b.is_ascii_digit()))?;
        if n > 65535 {
            return None;
        }
        let default = if scheme == "https" { 443 } else { 80 };
        if n != default {
            host = format!("{host}:{n}");
        }
    }
    let tail = tail
        .split('#')
        .next()
        .unwrap_or_default()
        .replace('\\', "/");
    let (path, query) = match tail.split_once('?') {
        Some((p, q)) => (p.to_owned(), q.to_owned()),
        None => (tail, String::new()),
    };
    let path = if path.is_empty() {
        "/".to_owned()
    } else {
        path
    };
    Some(Parsed {
        scheme,
        host,
        hostname,
        path,
        query,
        creds,
    })
}

/// Lowercased host of an https URL, trailing dot dropped; `None` for any other scheme, user info,
/// or unparsable input (`httpsHost`).
fn https_host(raw: &str) -> Option<String> {
    let u = parse_url(raw).filter(|u| u.scheme == "https" && !u.creds)?;
    let host = u.hostname.strip_suffix('.').unwrap_or(&u.hostname);
    (!host.is_empty()).then(|| host.to_owned())
}

/// `host` equals `domain` or is a subdomain of it; a domain needs a dot (`hostUnder`).
fn host_under(host: &str, domain: &str) -> bool {
    let d = domain.trim().to_lowercase();
    let d = d.trim_matches('.');
    d.contains('.') && (host == d || host.strip_suffix(d).is_some_and(|p| p.ends_with('.')))
}

/// True when the url host and the docs host each sit under one of the official domains, and
/// both are https (`catalogEntryIsOfficial`).
pub fn catalog_entry_is_official(e: &McpCatalogEntry) -> bool {
    let (Some(url_host), Some(docs_host)) = (https_host(&e.url), https_host(&e.docs_url)) else {
        return false;
    };
    let under = |h: &str| e.official_domains.iter().any(|d| host_under(h, d));
    under(&url_host) && under(&docs_host)
}

/// Scheme and host lowercased, default port and fragment dropped, path and query kept, trailing
/// slashes of the path dropped (`normalizeUrl`).
fn normalize_url(raw: &str) -> String {
    match parse_url(raw.trim()) {
        Some(u) => {
            let host = u.host.strip_suffix('.').unwrap_or(&u.host);
            let search = if u.query.is_empty() {
                String::new()
            } else {
                format!("?{}", u.query)
            };
            format!(
                "{}://{host}{}{search}",
                u.scheme,
                u.path.trim_end_matches('/')
            )
        }
        None => raw.trim().to_lowercase().trim_end_matches('/').to_owned(),
    }
}

/// The first configured server whose URL matches the entry's after normalizing both
/// (`configuredFor`).
pub fn configured_for<'a, T>(
    e: &McpCatalogEntry,
    servers: &'a [T],
    url_of: impl Fn(&T) -> &str,
) -> Option<&'a T> {
    let want = normalize_url(&e.url);
    servers.iter().find(|s| normalize_url(url_of(s)) == want)
}

const MAX_ORG_ENTRIES: usize = 200;
const MAX_URL: usize = 2048;

/// JS `String.length` (UTF-16 units).
fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// A trimmed string cut to `max` UTF-16 units, or "" when not a string (`capped`).
fn capped(v: Option<&Value>, max: usize) -> String {
    let Some(s) = v.and_then(Value::as_str) else {
        return String::new();
    };
    let units: Vec<u16> = s.trim().encode_utf16().take(max).collect();
    String::from_utf16_lossy(&units)
}

/// Lowercase, runs of non `[a-z0-9]` to "-", edge dashes dropped, 64 units (`slug`).
fn slug(v: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in v.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    // JS slices after trimming, so a cut can leave a trailing dash; kept.
    out.chars().take(64).collect()
}

fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
}

/// Validates the managed-policy list (untrusted JSON): keeps well-formed https entries, sets
/// `source` to org and fills defaults (`normalizeOrgCatalog`).
pub fn normalize_org_catalog(raw: &Value) -> Vec<McpCatalogEntry> {
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let mut out: Vec<McpCatalogEntry> = Vec::new();
    for r in items.iter().take(MAX_ORG_ENTRIES) {
        let Some(r) = r.as_object() else {
            continue;
        };
        let name = capped(r.get("name"), 80);
        let url = r
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if name.is_empty() || url.is_empty() || js_len(url) > MAX_URL {
            continue;
        }
        let Some(host) = https_host(url) else {
            continue;
        };
        let id = [slug(&capped(r.get("id"), 64)), slug(&name), slug(&host)]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        if id.is_empty() || out.iter().any(|e| e.id == id) {
            continue;
        }
        let docs_raw = r
            .get("docsUrl")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let docs_url = if js_len(docs_raw) <= MAX_URL && https_host(docs_raw).is_some() {
            docs_raw.to_owned()
        } else {
            String::new()
        };
        let str_of = |k: &str| r.get(k).and_then(Value::as_str);
        let verified = capped(r.get("verifiedOn"), 10);
        let note = capped(r.get("note"), 200);
        let vendor = capped(r.get("vendor"), 120);
        out.push(McpCatalogEntry {
            vendor: if vendor.is_empty() {
                name.clone()
            } else {
                vendor
            },
            category: str_of("category")
                .and_then(McpCategory::parse)
                .unwrap_or(McpCategory::Saas),
            url: url.to_owned(),
            transport: if str_of("transport") == Some("sse") {
                McpTransport::Sse
            } else {
                McpTransport::Http
            },
            auth: str_of("auth")
                .and_then(McpAuth::parse)
                .unwrap_or(McpAuth::Oauth),
            docs_url,
            official_domains: vec![host],
            verified_on: if is_iso_date(&verified) {
                verified
            } else {
                String::new()
            },
            note: (!note.is_empty()).then_some(note),
            source: McpSource::Org,
            id,
            name,
        });
    }
    out
}
