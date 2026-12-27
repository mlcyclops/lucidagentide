// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The licences of a package: LUCID's own, and the notices of every part others made. They are gathered from what is
//! really in the package. A part, an npm package, a crate or a font without a notice stops the build.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

type Result<T> = std::result::Result<T, String>;

/// Texts of licences that a package names without having the text with it.
const TEXTS: &str = "native/packaging/licenses/text";

/// The licence and notice files of a folder, those of its `fonts` too.
fn notice_files(dir: &Path) -> Vec<PathBuf> {
    let named = |p: &Path| {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let name = name.to_ascii_lowercase();
        let text = !Path::new(&name)
            .extension()
            .is_some_and(|e| ["rs", "ts", "js", "json", "pem"].iter().any(|x| e == *x));
        let words = ["licen", "copying", "notice", "third", "ofl", "ufl"];
        text && words.iter().any(|w| name.contains(w)) && p.is_file()
    };
    let mut out: Vec<_> = [dir.to_owned(), dir.join("fonts")]
        .iter()
        .filter_map(|d| fs::read_dir(d).ok())
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| named(p))
        .collect();
    out.sort();
    out
}

fn is_font(path: &str) -> bool {
    [".ttf", ".otf", ".woff", ".woff2"]
        .iter()
        .any(|e| path.ends_with(e))
}

fn read(path: &Path) -> Result<String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes)
        .replace('\r', "")
        .trim()
        .to_owned())
}

/// The licences to print for an SPDX expression: the first of an "or" that has a text here, all of an "and".
fn chosen(expression: &str, has: &dyn Fn(&str) -> bool) -> Option<Vec<String>> {
    let names: Vec<&str> = expression
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
        .filter(|w| !w.is_empty() && !["OR", "AND", "WITH"].contains(w))
        .collect();
    if expression.contains(" AND ") {
        let all = names.iter().all(|n| has(n));
        return all.then(|| names.iter().map(|n| (*n).to_owned()).collect());
    }
    let one = names.iter().find(|n| has(n))?;
    Some(vec![(*one).to_owned()])
}

/// Notices by text, so that a licence many packages share is printed once with all their names.
#[derive(Default)]
struct Book {
    by_text: BTreeMap<String, BTreeSet<String>>,
}

impl Book {
    /// The notices of the package `who` in `dir`, or the text of the licence it names.
    fn add(&mut self, repo: &Path, who: &str, dir: &Path, manifest: &Value) -> Result<()> {
        let files = notice_files(dir);
        let mut texts = files.iter().map(|f| read(f)).collect::<Result<Vec<_>>>()?;
        if texts.is_empty() {
            let named = manifest["license"].as_str().unwrap_or_default();
            let text = |n: &str| repo.join(TEXTS).join(format!("{n}.txt"));
            let chosen = chosen(named, &|n| text(n).is_file()).ok_or_else(|| {
                format!(
                    "{who} is in the package without a notice: no licence file in {}, and no text for {named:?} in {TEXTS}",
                    dir.display()
                )
            })?;
            texts = chosen
                .iter()
                .map(|n| read(&text(n)))
                .collect::<Result<Vec<_>>>()?;
        }
        for t in texts {
            self.by_text.entry(t).or_default().insert(who.to_owned());
        }
        Ok(())
    }

    fn print(&self) -> String {
        let mut entries: Vec<_> = self.by_text.iter().collect();
        entries.sort_by_key(|(_, who)| who.first().cloned());
        entries.iter().fold(String::new(), |mut out, (text, who)| {
            let who: Vec<_> = who.iter().map(String::as_str).collect();
            let _ = writeln!(out, "======== {} ========\n\n{text}\n\n", who.join(", "));
            out
        })
    }

    fn count(&self) -> usize {
        self.by_text
            .values()
            .flatten()
            .collect::<BTreeSet<_>>()
            .len()
    }
}

/// `serde`, or `serde 1.0 (by A, B)`: who made it belongs to a notice whose text names nobody.
fn title(name: &str, manifest: &Value) -> String {
    let mut out = name.to_owned();
    if let Some(v) = manifest["version"].as_str() {
        let _ = write!(out, " {v}");
    }
    let authors = manifest["authors"].as_array().into_iter().flatten();
    let authors: Vec<_> = authors.filter_map(Value::as_str).collect();
    if !authors.is_empty() {
        let _ = write!(out, " (by {})", authors.join("; "));
    }
    out
}

/// The crates that the package in `dir` is built from, for this system, with the names of `cfg` set.
fn crates(repo: &Path, dir: &str, cfg: Option<&str>, book: &mut Book) -> Result<()> {
    let host = Command::new("rustc")
        .arg("-vV")
        .output()
        .map_err(|e| format!("rustc: {e}"))?;
    let host = String::from_utf8_lossy(&host.stdout).into_owned();
    let host = host
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .ok_or("rustc names no host")?;
    let at = repo.join(dir);
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.args(["metadata", "--format-version=1", "--locked"])
        .args(["--filter-platform", host])
        .current_dir(&at);
    if let Some(cfg) = cfg {
        cmd.env("RUSTFLAGS", format!("--cfg {cfg}"));
    }
    let done = cmd.output().map_err(|e| format!("cargo metadata: {e}"))?;
    if !done.status.success() {
        let why = String::from_utf8_lossy(&done.stderr);
        return Err(format!("cargo metadata in {dir}: {why}"));
    }
    let data: Value = serde_json::from_slice(&done.stdout).map_err(|e| format!("{dir}: {e}"))?;
    let packages: BTreeMap<&str, &Value> = data["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| Some((p["id"].as_str()?, p)))
        .collect();
    let nodes: BTreeMap<&str, &Value> = data["resolve"]["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| Some((n["id"].as_str()?, n)))
        .collect();
    let folder = |p: &Value| {
        let manifest = Path::new(p["manifest_path"].as_str().unwrap_or_default());
        manifest.parent().map(Path::to_path_buf).unwrap_or_default()
    };
    let same = |a: &Path| a.canonicalize().ok() == at.canonicalize().ok();
    let root = packages.iter().find(|(_, p)| same(&folder(p)));
    let (root, _) = root.ok_or_else(|| format!("{dir} is no package"))?;
    let mut seen = BTreeSet::from([*root]);
    let mut open = vec![*root];
    while let Some(id) = open.pop() {
        let node = nodes
            .get(id)
            .ok_or_else(|| format!("{id} is not resolved"))?;
        for dep in node["deps"].as_array().into_iter().flatten() {
            let kinds = dep["dep_kinds"].as_array().into_iter().flatten();
            // Not what only builds or tests it.
            if kinds.clone().any(|k| k["kind"].is_null())
                && let Some(id) = dep["pkg"].as_str()
                && seen.insert(id)
            {
                open.push(id);
            }
        }
    }
    for id in seen {
        let p = packages.get(id).ok_or_else(|| format!("{id} is unknown"))?;
        let (name, dir) = (p["name"].as_str().unwrap_or_default(), folder(p));
        let ours = p["source"].is_null();
        // Ours has nothing to say but for the fonts inside.
        let fonts = fs::read_dir(dir.join("fonts")).is_ok_and(|mut d| {
            d.any(|e| e.is_ok_and(|e| is_font(&e.file_name().to_string_lossy())))
        });
        if !ours || fonts {
            let who = if ours {
                format!("fonts in {name}")
            } else {
                title(name, p)
            };
            if ours && notice_files(&dir).is_empty() {
                return Err(format!("{who} are in the app without a notice"));
            }
            book.add(repo, &who, &dir, p)?;
        }
    }
    Ok(())
}

/// What the notices are gathered from.
pub(crate) struct Contents<'a> {
    pub(crate) repo: &'a Path,
    /// The `resources` folder of the package.
    pub(crate) resources: &'a Path,
    pub(crate) list: &'a Value,
    /// `process.platform`.
    pub(crate) os: &'a str,
    /// The npm packages packed into bundles, as folders of the repository.
    pub(crate) bundled: &'a BTreeSet<String>,
    /// Every file of the package, from `resources`.
    pub(crate) files: &'a [String],
}

impl Contents<'_> {
    /// Fills `dir` and returns a line that says what is in it.
    ///
    /// # Errors
    /// A part of the package has no notice; the error names it.
    pub(crate) fn write(&self, dir: &Path) -> Result<String> {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let put = |name: &str, text: &str| {
            fs::write(dir.join(name), format!("{}\n", text.trim_end()))
                .map_err(|e| format!("{name}: {e}"))
        };
        put(
            "THIRD-PARTY-NOTICES.md",
            &read(&self.repo.join("THIRD-PARTY-NOTICES.md"))?,
        )?;

        let mut rust = Book::default();
        crates(self.repo, "native/crates/lucid-app", None, &mut rust)?;
        let mut parts = String::new();
        for part in self.list["parts"].as_array().into_iter().flatten() {
            if part["os"].as_str().is_some_and(|os| os != self.os) {
                continue;
            }
            let name = part["name"].as_str().unwrap_or_default();
            if let Some(cargo) = part["cargo"].as_str() {
                let lib = part["lib"].as_str().map(|l| format!("{cargo}/crates/{l}"));
                crates(
                    self.repo,
                    lib.as_deref().unwrap_or(cargo),
                    part["cfg"].as_str(),
                    &mut rust,
                )?;
            } else if part["bundle"].is_null() {
                self.part(name, &part["license"], &mut parts)?;
            }
        }
        for (path, license) in self.list["vendored"].as_object().into_iter().flatten() {
            self.part(path, license, &mut parts)?;
        }
        put("parts.txt", &parts)?;
        put("rust-crates.txt", &rust.print())?;

        let mut npm = Book::default();
        for package in self.bundled {
            self.npm(&self.repo.join(package), &mut npm)?;
        }
        for f in self
            .files
            .iter()
            .filter(|f| f.contains("node_modules/") && f.ends_with("/package.json"))
        {
            let folder = &f[..f.len() - "/package.json".len()];
            let (_, inside) = folder.rsplit_once("node_modules/").unwrap_or_default();
            // `a` or `@scope/a`, not a manifest deeper in the package. Most have their licence with them.
            let depth = if inside.starts_with('@') { 2 } else { 1 };
            let at = self.resources.join(folder);
            if inside.split('/').count() == depth && notice_files(&at).is_empty() {
                self.npm(&at, &mut npm)?;
            }
        }
        put("npm-packages.txt", &npm.print())?;

        let vendored: Vec<_> = self.list["vendored"]
            .as_object()
            .into_iter()
            .flatten()
            .collect();
        let own = |f: &&String| is_font(f) && !f.contains("node_modules/");
        if let Some(f) = self
            .files
            .iter()
            .filter(own)
            .find(|f| !vendored.iter().any(|(v, _)| f.starts_with(v.as_str())))
        {
            return Err(format!(
                "the font {f} is in the package without a notice: name its folder in parts.json, `vendored`"
            ));
        }
        Ok(format!(
            "notices of {} crates and {} npm packages beside those that have their own",
            rust.count(),
            npm.count()
        ))
    }

    fn npm(&self, dir: &Path, book: &mut Book) -> Result<()> {
        let manifest = serde_json::from_str::<Value>(&read(&dir.join("package.json"))?)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = manifest["name"].as_str().unwrap_or_default();
        book.add(self.repo, &title(name, &manifest), dir, &manifest)
    }

    /// The notice of one entry: files of the repository, or `own` for what LUCID made itself.
    fn part(&self, name: &str, license: &Value, out: &mut String) -> Result<()> {
        if license == "own" {
            return Ok(());
        }
        let files: Vec<_> = license
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if files.is_empty() {
            return Err(format!(
                "{name} is in the package without a notice: parts.json, `license`"
            ));
        }
        for f in files {
            let f = f.replace("{os}", self.os).replace(
                "{arch}",
                if cfg!(target_arch = "aarch64") {
                    "arm64"
                } else {
                    "x64"
                },
            );
            let _ = writeln!(
                out,
                "======== {name} ========\n\n{}\n\n",
                read(&self.repo.join(f))?
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("lucid-licenses-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("a")).expect("folder");
        dir
    }

    #[test]
    fn an_expression_gives_one_of_an_or_and_all_of_an_and() {
        let has = |n: &str| ["MIT", "Zlib"].contains(&n);
        let some = |names: &[&str]| Some(names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>());
        assert_eq!(chosen("Apache-2.0 OR MIT", &has), some(&["MIT"]));
        assert_eq!(chosen("(MIT AND Zlib)", &has), some(&["MIT", "Zlib"]));
        assert_eq!(chosen("MIT AND Unicode-3.0", &has), None);
        assert_eq!(chosen("", &has), None);
    }

    #[test]
    fn a_package_brings_its_file_or_the_text_of_its_licence_or_stops() {
        let repo = folder("book");
        fs::create_dir_all(repo.join(TEXTS)).expect("texts");
        fs::write(repo.join(TEXTS).join("MIT.txt"), "the MIT text").expect("text");
        let mut book = Book::default();
        let e = book.add(
            &repo,
            "a 1",
            &repo.join("a"),
            &json!({ "license": "Odd-1.0" }),
        );
        let e = e.expect_err("no text");
        assert!(e.contains("a 1") && e.contains("Odd-1.0"), "{e}");
        let mit = json!({ "license": "MIT" });
        book.add(&repo, "a 1", &repo.join("a"), &mit).expect("text");
        book.add(&repo, "b 2", &repo.join("a"), &mit).expect("text");
        assert!(book.print().contains("== a 1, b 2 =="), "{}", book.print());
        fs::write(repo.join("a/LICENSE-ZLIB"), "own words").expect("file");
        book.add(&repo, "c 3", &repo.join("a"), &mit).expect("file");
        assert!(book.print().contains("c 3 ========\n\nown words"));
        assert_eq!(book.count(), 3);
        fs::remove_dir_all(repo).expect("cleanup");
    }

    #[test]
    fn a_part_a_font_or_an_npm_package_without_a_notice_is_named() {
        let repo = folder("contents");
        let list = json!({ "vendored": { "repo/v": ["a/LICENSE"] } });
        let of = |files: &[&str], check: &dyn Fn(&Contents<'_>) -> Result<String>| {
            let files: Vec<_> = files.iter().map(|f| (*f).to_owned()).collect();
            check(&Contents {
                repo: &repo,
                resources: &repo,
                list: &list,
                os: "linux",
                bundled: &BTreeSet::new(),
                files: &files,
            })
        };
        let part = |license: Value| {
            of(&[], &|c| {
                let mut out = String::new();
                c.part("new part", &license, &mut out).map(|()| out)
            })
        };
        assert!(part(json!(null)).expect_err("none").contains("new part"));
        assert_eq!(part(json!("own")), Ok(String::new()));
        fs::write(repo.join("a/LICENSE"), "words").expect("file");
        assert!(
            part(json!(["a/LICENSE"]))
                .expect("a file")
                .contains("words")
        );
        assert!(part(json!(["a/gone"])).is_err());
        assert!(is_font("repo/x/y.woff2") && !is_font("repo/x/y.ts"));
        fs::remove_dir_all(repo).expect("cleanup");
    }
}
