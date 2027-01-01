// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! Where the feed is, which addresses belong to it, and the `latest*.yml` electron-builder writes.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use url::Url;

/// The repository whose releases are the public feed.
pub const REPOSITORY: &str = "https://github.com/mlcyclops/lucidagentide";
/// The hosts GitHub serves a release from: the page, then where an asset redirects to.
const GITHUB_HOSTS: [&str; 3] = [
    "github.com",
    "objects.githubusercontent.com",
    "release-assets.githubusercontent.com",
];

/// The feed of an install (the managed `updateChannel`; `managed` has none).
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Source {
    /// The public GitHub releases.
    Github,
    /// A customer's own mirror (`updateFeedUrl`): electron-updater's generic provider.
    Mirror(Url),
}

/// Never prints a mirror's address, which may carry credentials.
impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Github => "Source::Github",
            Self::Mirror(_) => "Source::Mirror(..)",
        })
    }
}

impl Source {
    /// The mirror at `url`, or `None` when it is no address a download may come from: https, or plain http
    /// on this computer.
    pub fn mirror(url: &str) -> Option<Self> {
        let mut url = Url::parse(url).ok()?;
        url.host()?;
        if url.scheme() != "https" && !(url.scheme() == "http" && is_loopback(&url)) {
            return None;
        }
        // The files are named relative to the folder, with or without its last slash.
        if !url.path().ends_with('/') {
            let path = format!("{}/", url.path());
            url.set_path(&path);
        }
        Some(Self::Mirror(url))
    }

    /// Whether a request may go to `url`, the first one and each redirect.
    pub(crate) fn allows(&self, url: &Url) -> bool {
        match self {
            Self::Github => {
                url.scheme() == "https"
                    && url.port().is_none()
                    && url.host_str().is_some_and(|h| GITHUB_HOSTS.contains(&h))
            }
            Self::Mirror(feed) => url.origin() == feed.origin(),
        }
    }

    /// Where a person gets `version` by hand. It is shown and opened, so a mirror's credentials stay out of it.
    pub fn download_page(&self, version: &str) -> String {
        match self {
            Self::Github => format!("{REPOSITORY}/releases/tag/v{version}"),
            Self::Mirror(url) => {
                let mut url = url.clone();
                // Neither fails for an address with a host, which a mirror has.
                let _ = url.set_username("");
                let _ = url.set_password(None);
                url.into()
            }
        }
    }
}

fn is_loopback(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

/// The feed file of a system, by Node's name for it.
pub(crate) fn feed_name(platform: &str) -> &'static str {
    match platform {
        "win32" => "latest.yml",
        "darwin" => "latest-mac.yml",
        _ => "latest-linux.yml",
    }
}

/// One file of a release, as the feed names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeedFile {
    pub(crate) url: String,
    pub(crate) sha512: [u8; 64],
    pub(crate) size: u64,
}

/// A `latest*.yml`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Feed {
    pub(crate) version: String,
    pub(crate) files: Vec<FeedFile>,
}

/// Whether `v` is a release version that is safe to show and to name a folder with.
fn is_version(v: &str) -> bool {
    v.len() <= 64
        && v.starts_with(|c: char| c.is_ascii_digit())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
}

/// Reads the part of YAML electron-builder writes: `version:` and the `files:` list with `url`, `sha512`
/// and `size`, and the `appImage:` list of the same form, which the old app does not read. Every other
/// key, with its indented block (release notes), is passed over. A file without all three is dropped.
pub(crate) fn parse(text: &str) -> Result<Feed, &'static str> {
    let mut version = None;
    let mut files = Vec::new();
    let mut in_files = false;
    let mut item: (Option<String>, Option<[u8; 64]>, Option<u64>) = (None, None, None);
    let mut finish = |item: &mut (Option<String>, Option<[u8; 64]>, Option<u64>)| {
        if let (Some(url), Some(sha512), Some(size)) = std::mem::take(item)
            && size > 0
        {
            files.push(FeedFile { url, sha512, size });
        }
    };
    for line in text.lines() {
        let indented = line.starts_with([' ', '-']);
        let mut rest = line.trim_start();
        if !indented {
            in_files = matches!(rest.trim_end(), "files:" | "appImage:");
        } else if !in_files {
            continue;
        } else if let Some(next) = rest.strip_prefix("- ") {
            finish(&mut item);
            rest = next;
        }
        let Some((key, value)) = rest.split_once(':') else {
            continue;
        };
        let value = unquoted(value.trim());
        match (indented, key) {
            (false, "version") => version = Some(value.to_owned()),
            (true, "url") => item.0 = Some(value.to_owned()),
            (true, "sha512") => {
                item.1 = STANDARD.decode(value).ok().and_then(|d| d.try_into().ok());
            }
            (true, "size") => item.2 = value.parse().ok(),
            _ => {}
        }
    }
    finish(&mut item);
    let version = version
        .filter(|v| is_version(v))
        .ok_or("it names no version")?;
    if files.is_empty() {
        return Err("it names no file with a size and a hash");
    }
    Ok(Feed { version, files })
}

fn unquoted(v: &str) -> &str {
    ['\'', '"']
        .into_iter()
        .find_map(|q| v.strip_prefix(q)?.strip_suffix(q))
        .unwrap_or(v)
}

/// The pre-release channel of `version`: `beta` of `2.8.2-beta.5`.
pub(crate) fn channel(version: &str) -> Option<&str> {
    let (_, pre) = version.split_once('-')?;
    pre.split('.').next()
}

/// The newest release a pre-release build takes, from GitHub's `releases.atom` (newest first): one of its own
/// channel or a stable one, as electron-updater picks with `allowPrerelease`. Tags that are no version (the
/// rolling `latest`) are passed over.
pub(crate) fn pick_tag<'a>(atom: &'a str, running: &str) -> Option<&'a str> {
    let own = channel(running);
    atom.split("/releases/tag/")
        .skip(1)
        .filter_map(|after| after.split(['"', '<']).next())
        .find(|tag| {
            tag.strip_prefix('v')
                .is_some_and(|v| is_version(v) && channel(v).is_none_or(|c| Some(c) == own))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str =
        "z4PhNX7vuL3xVChQ1m2AB9Yg5AULVxXcg/SpIdNs6c5H0NE8XYXysP+DGNKHfuwvY7kxvUdBeoGlODJ6+SfaPg==";

    #[test]
    fn a_feed_as_electron_builder_writes_it_is_read() {
        let text = format!(
            "version: 2.9.0\nfiles:\n  - url: LucidAgent-x86_64.AppImage\n    sha512: {HASH}\n    size: 10\n    blockMapSize: 4\n  - url: lucidagentide-desktop_2.9.0_amd64.deb\n    sha512: {HASH}\n    size: 11\npath: LucidAgent-x86_64.AppImage\nsha512: {HASH}\nreleaseNotes: |-\n  version: 0.0.1\n  - url: evil.exe\nreleaseDate: '2026-12-29T23:38:09.123Z'\n"
        );
        let feed = parse(&text).expect("a feed");
        assert_eq!(feed.version, "2.9.0");
        let files: Vec<_> = feed
            .files
            .iter()
            .map(|f| (f.url.as_str(), f.size))
            .collect();
        assert_eq!(
            files,
            [
                ("LucidAgent-x86_64.AppImage", 10),
                ("lucidagentide-desktop_2.9.0_amd64.deb", 11)
            ]
        );
    }

    #[test]
    fn a_feed_that_cannot_be_checked_is_refused() {
        let file = format!("files:\n  - url: a.exe\n    sha512: {HASH}\n    size: 10\n");
        for bad in [
            file.clone(),
            format!("version: ../../x\n{file}"),
            "version: 2.9.0\nfiles:\n  - url: a.exe\n    size: 10\n".to_owned(),
            format!("version: 2.9.0\nfiles:\n  - url: a.exe\n    sha512: {HASH}\n"),
            "version: 2.9.0\nfiles:\n  - url: a.exe\n    sha512: c2hvcnQ=\n    size: 10\n"
                .to_owned(),
            "<html>Sign in to continue</html>".to_owned(),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_the_feeds_own_hosts_are_asked() {
        let at = |u: &str| Url::parse(u).expect("url");
        let github = Source::Github;
        assert!(github.allows(&at("https://release-assets.githubusercontent.com/a?sig=1")));
        assert!(github.allows(&at("https://github.com/mlcyclops/lucidagentide")));
        for other in [
            "http://github.com/a",
            "https://github.com.evil.example/a",
            "https://evil.example/github.com",
            "https://github.com:8443/a",
            "https://raw.githubusercontent.com/a",
        ] {
            assert!(!github.allows(&at(other)), "{other}");
        }
        let mirror = Source::mirror("https://mirror.corp.example/lucid").expect("mirror");
        assert!(mirror.allows(&at("https://mirror.corp.example/other/a.exe")));
        for other in [
            "http://mirror.corp.example/lucid/a.exe",
            "https://mirror.corp.example:444/lucid/a.exe",
            "https://cdn.corp.example/lucid/a.exe",
        ] {
            assert!(!mirror.allows(&at(other)), "{other}");
        }
        assert!(Source::mirror("http://mirror.corp.example/").is_none());
        assert!(Source::mirror("file:///tmp/feed/").is_none());
    }

    #[test]
    fn the_download_page_names_no_credentials() {
        let mirror = Source::mirror("https://user:word@mirror.corp.example/lucid").expect("mirror");
        assert_eq!(
            mirror.download_page("1.1.0"),
            "https://mirror.corp.example/lucid/"
        );
    }

    #[test]
    fn a_beta_takes_its_channel_or_a_stable_release() {
        let atom = |tags: &[&str]| {
            let link = |t: &&str| format!("<link href=\"{REPOSITORY}/releases/tag/{t}\"/>");
            tags.iter().map(link).collect::<Vec<_>>().concat()
        };
        let all = atom(&["latest", "v2.9.0-alpha.1", "v2.8.5-beta.1", "v2.8.4"]);
        assert_eq!(pick_tag(&all, "2.8.2-beta.4"), Some("v2.8.5-beta.1"));
        let stable = atom(&["v2.8.4", "v2.8.2-beta.6"]);
        assert_eq!(pick_tag(&stable, "2.8.2-beta.4"), Some("v2.8.4"));
        assert_eq!(pick_tag("<feed/>", "2.8.2-beta.4"), None);
    }
}
