// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The "Quick connect" MCP catalog (port of `desktop/renderer/mcp_catalog.ts`, ADR-0616): the community table of
//! vendor-published remote MCP servers, the official-domain check, the match against configured servers, and the
//! validation of the org's managed list (untrusted JSON). URLs are parsed with the WHATWG parser of the `url`
//! crate, as `new URL()` does.
//!
//! The catalog is a `'static` slice; `Debug` of an entry leaves out the URLs (an org's
//! endpoint may carry a key in its query).

use std::collections::HashSet;
use std::fmt;
use std::sync::LazyLock;

use serde_json::{Value, json};
use url::Url;

use crate::jsnode::js_trim;

/// Declares a closed string union: the variants, `ALL`, `as_str` (the wire spelling) and `parse`.
macro_rules! wire_enum {
    ($(#[$doc:meta])* $name:ident { $($(#[$vdoc:meta])* $variant:ident = $wire:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[expect(clippy::exhaustive_enums, reason = "closed set mirrored from TS")]
        pub enum $name { $($(#[$vdoc])* $variant),+ }

        impl $name {
            /// Every variant, in declaration order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The TS string literal.
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $wire),+ }
            }

            /// The variant spelled `s`; `None` for anything else.
            pub fn parse(s: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.as_str() == s)
            }
        }
    };
}

wire_enum!(
    /// A catalog category (`McpCatalogCategory`).
    McpCatalogCategory {
        /// Cloud.
        Cloud = "cloud",
        /// Developer tools.
        Developer = "developer",
        /// Productivity.
        Productivity = "productivity",
        /// Email and calendar.
        Email = "email",
        /// Business apps.
        Saas = "saas",
        /// Social media.
        Social = "social",
        /// Design and web.
        Design = "design",
        /// Data and AI.
        Data = "data",
        /// Payments.
        Payments = "payments",
    }
);

impl McpCatalogCategory {
    /// The display label (`MCP_CATEGORY_LABEL`).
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
}

wire_enum!(
    /// How a server signs in (`McpCatalogAuth`).
    McpCatalogAuth {
        /// OAuth sign-in.
        Oauth = "oauth",
        /// A pasted bearer token.
        Token = "token",
        /// No sign-in.
        None = "none",
    }
);

wire_enum!(
    /// The only two transports the LUCID MCP store speaks.
    McpTransport {
        /// Streamable HTTP.
        Http = "http",
        /// Legacy SSE.
        Sse = "sse",
    }
);

wire_enum!(
    /// Where an entry came from.
    McpCatalogSource {
        /// The built-in community table.
        Community = "community",
        /// The managed policy list.
        Org = "org",
    }
);

/// One Quick connect entry (`McpCatalogEntry`).
#[derive(Clone, PartialEq, Eq)]
#[expect(
    clippy::exhaustive_structs,
    reason = "plain data mirrored from the TS interface"
)]
pub struct McpCatalogEntry {
    /// Stable slug.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Legal or brand owner.
    pub vendor: String,
    /// Category.
    pub category: McpCatalogCategory,
    /// Official remote endpoint, https only.
    pub url: String,
    /// Transport.
    pub transport: McpTransport,
    /// Sign-in kind.
    pub auth: McpCatalogAuth,
    /// The vendor's own page that publishes the endpoint, or "".
    pub docs_url: String,
    /// Registrable domains the vendor owns.
    pub official_domains: Vec<String>,
    /// ISO date the entry was checked, or "".
    pub verified_on: String,
    /// One short sentence.
    pub note: Option<String>,
    /// Where it came from.
    pub source: McpCatalogSource,
}

impl McpCatalogEntry {
    /// The entry as the TypeScript engine writes it.
    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "id": self.id,
            "name": self.name,
            "vendor": self.vendor,
            "category": self.category.as_str(),
            "url": self.url,
            "transport": self.transport.as_str(),
            "auth": self.auth.as_str(),
            "docsUrl": self.docs_url,
            "officialDomains": self.official_domains,
            "verifiedOn": self.verified_on,
        });
        if let Some(note) = &self.note {
            out["note"] = json!(note);
        }
        out["source"] = json!(self.source.as_str());
        out
    }
}

impl fmt::Debug for McpCatalogEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpCatalogEntry")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Sign-in help shown for an OAuth server (`MCP_OAUTH_HINT`).
pub const MCP_OAUTH_HINT: &str = "To sign in to an OAuth server, type /mcp reauth followed by the server name in chat; omp opens the vendor's sign-in page in your browser.";

const VERIFIED: &str = "2026-11-20";

/// id, name, vendor, category, url, auth, docs url, official domains, note. Every seed speaks streamable HTTP.
type Seed = (
    &'static str,
    &'static str,
    &'static str,
    McpCatalogCategory,
    &'static str,
    McpCatalogAuth,
    &'static str,
    &'static [&'static str],
    Option<&'static str>,
);

use McpCatalogAuth as A;
use McpCatalogCategory as C;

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
        Some(
            "Developer Preview: join Google's preview program and create your own Google Cloud OAuth client.",
        ),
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
        Some(
            "Developer Preview: join Google's preview program and create your own Google Cloud OAuth client.",
        ),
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
        Some("Meta signs in only the clients it lists; other clients need a Meta app ID."),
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
        Some("Meta signs in only the clients it lists; other clients need a Meta app ID."),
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

static COMMUNITY: LazyLock<Vec<McpCatalogEntry>> = LazyLock::new(|| {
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
                source: McpCatalogSource::Community,
            },
        )
        .collect()
});

/// The community catalog (`MCP_COMMUNITY_CATALOG`), in table order.
pub fn community_catalog() -> &'static [McpCatalogEntry] {
    &COMMUNITY
}

/// Lowercased host of an https URL without its trailing dot; `None` for any other scheme, credentials in the URL,
/// or unparsable input (`httpsHost`).
fn https_host(raw: &str) -> Option<String> {
    let url = Url::parse(raw).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host_str()?.to_lowercase();
    let host = host.strip_suffix('.').unwrap_or(&host);
    (!host.is_empty()).then(|| host.to_owned())
}

/// `host` equals `domain` or is a subdomain of it; a domain needs a dot, so a bare TLD never vouches.
fn host_under(host: &str, domain: &str) -> bool {
    let domain = js_trim(domain).to_lowercase();
    let domain = domain.trim_matches('.');
    domain.contains('.')
        && host
            .strip_suffix(domain)
            .is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
}

/// True when the url host and the docs host each equal or sit under one of the official domains, and both URLs are
/// https (`catalogEntryIsOfficial`).
pub fn catalog_entry_is_official(e: &McpCatalogEntry) -> bool {
    let (Some(url_host), Some(docs_host)) = (https_host(&e.url), https_host(&e.docs_url)) else {
        return false;
    };
    let under = |host: &str| e.official_domains.iter().any(|d| host_under(host, d));
    under(&url_host) && under(&docs_host)
}

/// Scheme and host lowercased, path and query kept, trailing slashes of the path dropped (`normalizeUrl`).
fn normalize_url(raw: &str) -> String {
    let raw = js_trim(raw);
    let Ok(url) = Url::parse(raw) else {
        return raw.to_lowercase().trim_end_matches('/').to_owned();
    };
    let mut host = url.host_str().unwrap_or_default().to_owned();
    if let Some(port) = url.port() {
        host = format!("{host}:{port}");
    }
    let host = host.strip_suffix('.').unwrap_or(&host);
    let path = url.path().trim_end_matches('/');
    let (mark, query) = match url.query() {
        Some(q) if !q.is_empty() => ("?", q),
        _ => ("", ""),
    };
    format!("{}://{host}{path}{mark}{query}", url.scheme())
}

/// The first configured server whose URL matches the entry's after normalizing both (`configuredFor`). `url_of`
/// returns `None` for a server without a string URL, which never matches.
pub fn configured_for<'a, T>(
    e: &McpCatalogEntry,
    servers: &'a [T],
    url_of: impl Fn(&T) -> Option<&str>,
) -> Option<&'a T> {
    let want = normalize_url(&e.url);
    servers
        .iter()
        .find(|s| url_of(s).is_some_and(|url| normalize_url(url) == want))
}

const MAX_ORG_ENTRIES: usize = 200;
const MAX_URL: usize = 2048;

/// JS `String.length` (UTF-16 units).
fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The string at `v`, trimmed and cut to `max` UTF-16 units; "" when not a string (`capped`). A cut surrogate pair
/// becomes U+FFFD (the TS keeps the lone surrogate).
fn capped(v: Option<&Value>, max: usize) -> String {
    let Some(s) = v.and_then(Value::as_str) else {
        return String::new();
    };
    let units: Vec<u16> = js_trim(s).encode_utf16().take(max).collect();
    String::from_utf16_lossy(&units)
}

/// Lowercase, each run outside `[a-z0-9]` one "-", edge dashes dropped, then cut to 64 (which may leave a
/// trailing dash, as in the TS).
fn slug(v: &str) -> String {
    v.to_lowercase()
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
        .chars()
        .take(64)
        .collect()
}

/// `^\d{4}-\d{2}-\d{2}$`.
fn is_iso_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// Validates the managed-policy list (untrusted JSON): keeps well-formed https entries among the first 200, sets
/// the source to org and fills defaults (`normalizeOrgCatalog`).
pub fn normalize_org_catalog(raw: &Value) -> Vec<McpCatalogEntry> {
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let mut ids = HashSet::new();
    items
        .iter()
        .take(MAX_ORG_ENTRIES)
        .filter_map(|item| {
            let entry = org_entry(item)?;
            ids.insert(entry.id.clone()).then_some(entry)
        })
        .collect()
}

fn org_entry(item: &Value) -> Option<McpCatalogEntry> {
    let r = item.as_object()?;
    let text = |k: &str| r.get(k).and_then(Value::as_str);
    let name = capped(r.get("name"), 80);
    let url = js_trim(text("url").unwrap_or_default());
    if name.is_empty() || url.is_empty() || utf16_len(url) > MAX_URL {
        return None;
    }
    let host = https_host(url)?;
    let id = [slug(&capped(r.get("id"), 64)), slug(&name), slug(&host)]
        .into_iter()
        .find(|s| !s.is_empty())?;
    let docs = js_trim(text("docsUrl").unwrap_or_default());
    let docs_url = if utf16_len(docs) <= MAX_URL && https_host(docs).is_some() {
        docs.to_owned()
    } else {
        String::new()
    };
    let vendor = capped(r.get("vendor"), 120);
    let verified = capped(r.get("verifiedOn"), 10);
    let note = capped(r.get("note"), 200);
    Some(McpCatalogEntry {
        vendor: if vendor.is_empty() {
            name.clone()
        } else {
            vendor
        },
        category: text("category")
            .and_then(McpCatalogCategory::parse)
            .unwrap_or(McpCatalogCategory::Saas),
        url: url.to_owned(),
        transport: if text("transport") == Some("sse") {
            McpTransport::Sse
        } else {
            McpTransport::Http
        },
        auth: text("auth")
            .and_then(McpCatalogAuth::parse)
            .unwrap_or(McpCatalogAuth::Oauth),
        docs_url,
        official_domains: vec![host],
        verified_on: if is_iso_date(&verified) {
            verified
        } else {
            String::new()
        },
        note: (!note.is_empty()).then_some(note),
        source: McpCatalogSource::Org,
        id,
        name,
    })
}
