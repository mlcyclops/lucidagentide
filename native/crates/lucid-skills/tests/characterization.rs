//! Characterization tests for the modules the TS tree has no tests for (`guides_manifest`, plugins/mcp, plugins/ports).

use lucid_base::url_policy::{PLUGIN_PORT_MAX, PLUGIN_PORT_MIN, plugin_origin};
use lucid_skills::guides_manifest::{GUIDE_FILES, guide_file};
use lucid_skills::mcp::{EnvVar, PluginMcpRegistry, PluginMcpServer};

// ---- guides_manifest ----

#[test]
fn guides_has_19_entries_in_declaration_order() {
    assert_eq!(GUIDE_FILES.len(), 19);
    assert_eq!(GUIDE_FILES[0], ("choosing", "choosing_a_provider.html"));
    assert_eq!(GUIDE_FILES[3], ("antigravity-cli", "gemini_plans.html"));
    assert_eq!(GUIDE_FILES[18], ("typesafe", "typesafe_plans.html"));
}

#[test]
fn guides_ids_are_unique_and_files_are_html() {
    let mut ids: Vec<&str> = GUIDE_FILES.iter().map(|(id, _)| *id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), GUIDE_FILES.len());
    assert!(GUIDE_FILES.iter().all(|(_, f)| {
        std::path::Path::new(f)
            .extension()
            .is_some_and(|e| e == "html")
            && !f.contains('/')
    }));
}

#[test]
fn guide_file_resolves_every_entry() {
    for (id, file) in GUIDE_FILES {
        assert_eq!(guide_file(id), Some(*file), "{id}");
    }
}

#[test]
fn guide_file_shares_guides_between_providers() {
    for id in ["google", "google-vertex", "antigravity-cli"] {
        assert_eq!(guide_file(id), Some("gemini_plans.html"));
    }
    for id in [
        "openrouter",
        "deepseek",
        "moonshot",
        "qwen-portal",
        "zai",
        "minimax",
        "groq",
    ] {
        assert_eq!(guide_file(id), Some("openweight_plans.html"));
    }
    assert_eq!(guide_file("elevenlabs"), Some("choosing_a_provider.html"));
}

#[test]
fn guide_file_is_exact_and_absent_for_unknown_ids() {
    for id in [
        "",
        "unknown",
        "Choosing",
        " choosing",
        "openai\n",
        "__proto__",
        "constructor",
        "toString",
    ] {
        assert_eq!(guide_file(id), None, "{id:?}");
    }
}

// ---- ports ----

#[test]
fn ports_range_constants() {
    assert_eq!((PLUGIN_PORT_MIN, PLUGIN_PORT_MAX), (47100, 47899));
}

#[test]
fn plugin_origin_accepts_loopback_hosts_in_range() {
    assert_eq!(
        plugin_origin("http://localhost:47100").as_deref(),
        Some("http://localhost:47100")
    );
    assert_eq!(
        plugin_origin("http://127.0.0.1:47899/x?y=1#z").as_deref(),
        Some("http://127.0.0.1:47899")
    );
    assert_eq!(
        plugin_origin("http://LOCALHOST:47500/path").as_deref(),
        Some("http://localhost:47500")
    );
    assert_eq!(
        plugin_origin("http://user:pw@localhost:47100/").as_deref(),
        Some("http://localhost:47100")
    );
}

#[test]
fn plugin_origin_range_edges() {
    assert_eq!(plugin_origin("http://localhost:47099/"), None);
    assert_eq!(plugin_origin("http://localhost:47900/"), None);
    assert!(plugin_origin("http://localhost:47100/").is_some());
    assert!(plugin_origin("http://localhost:47899/").is_some());
}

#[test]
fn plugin_origin_refuses_other_shapes() {
    for u in [
        "http://localhost/",
        "http://localhost:80/",
        "https://localhost:47100/",
        "http://example.com:47100/",
        "http://[::1]:47100/",
        "http://0.0.0.0:47100/",
        "ftp://localhost:47100/",
        "not a url",
        "",
        "http://localhost:0/",
        "http://localhost:65536/",
    ] {
        assert_eq!(plugin_origin(u), None, "{u:?}");
    }
}

// ---- mcp ----

fn srv(name: &str) -> PluginMcpServer {
    PluginMcpServer {
        name: name.into(),
        command: format!("bin-{name}"),
        args: vec![],
        env: vec![],
    }
}

#[test]
fn mcp_starts_empty() {
    assert_eq!(PluginMcpRegistry::default().servers(), []);
}

#[test]
fn mcp_servers_are_in_id_order_not_insertion_order() {
    let mut r = PluginMcpRegistry::default();
    for id in ["c", "a", "b"] {
        r.set(id, srv(id));
    }
    let names: Vec<String> = r.servers().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["a", "b", "c"]);
}

#[test]
fn mcp_set_replaces_the_entry_for_an_id() {
    let mut r = PluginMcpRegistry::default();
    r.set("a", srv("a"));
    let newer = PluginMcpServer {
        name: "a".into(),
        command: "two".into(),
        args: vec!["--x".into()],
        env: vec![EnvVar {
            name: "K".into(),
            value: "V".into(),
        }],
    };
    r.set("a", newer.clone());
    assert_eq!(r.servers(), vec![newer]);
}

#[test]
fn mcp_remove_reports_whether_anything_was_registered() {
    let mut r = PluginMcpRegistry::default();
    assert!(!r.remove("a"));
    r.set("a", srv("a"));
    assert!(r.remove("a"));
    assert!(!r.remove("a"));
    assert_eq!(r.servers(), []);
}

#[test]
fn mcp_orders_ascii_digits_and_prefixes_bytewise() {
    let mut r = PluginMcpRegistry::default();
    for id in ["a2", "a10", "a1", "a"] {
        r.set(id, srv(id));
    }
    let names: Vec<String> = r.servers().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["a", "a1", "a10", "a2"]);
}

#[test]
fn mcp_uppercase_sorts_before_lowercase_unlike_ts_locale_compare() {
    // TS (localeCompare) gives [a, B]; Rust byte order gives [B, a]. Kept on purpose, see PORTING.md.
    let mut r = PluginMcpRegistry::default();
    r.set("a", srv("a"));
    r.set("B", srv("B"));
    let names: Vec<String> = r.servers().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["B", "a"]);
}
