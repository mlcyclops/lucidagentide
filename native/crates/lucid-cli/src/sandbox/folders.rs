// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! LUCID's own folders (`installFolders`, `readOnlyRoots`, `pathCovered`, `bwrapExecRoot` and `bwrapHostBinds`
//! of `harness/runs/sandbox_exec.ts`): which folders the contained program can read and not write, and which
//! paths of a start need a mount of their own.
//!
//! Paths are text with `/` between the names, handled as Node's `path.posix` handles them, because they become
//! arguments and profile text.

use std::path::Path;

use crate::repo::Env;

/// Node's `posix.normalize`.
fn normalize(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let abs = path.starts_with('/');
    let mut out: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !abs {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let body = out.join("/");
    let trailing = if path.ends_with('/') { "/" } else { "" };
    match (abs, body.is_empty()) {
        (true, true) => "/".to_owned(),
        (true, false) => format!("/{body}{trailing}"),
        (false, true) => format!(".{trailing}"),
        (false, false) => format!("{body}{trailing}"),
    }
}

/// Node's `posix.join`.
pub(crate) fn join(parts: &[&str]) -> String {
    let joined: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    normalize(&joined.join("/"))
}

/// Node's `posix.dirname`.
pub(crate) fn dirname(path: &str) -> &str {
    let Some(end) = path.trim_end_matches('/').rfind('/') else {
        return if path.starts_with('/') { "/" } else { "." };
    };
    let dir = path.get(..end).unwrap_or("").trim_end_matches('/');
    match (dir.is_empty(), end) {
        (true, 1) => "//",
        (true, _) => "/",
        (false, _) => dir,
    }
}

/// Node's `posix.basename`.
pub(crate) fn basename(path: &str) -> &str {
    let name = path.trim_end_matches('/');
    name.rfind('/')
        .and_then(|i| name.get(i + 1..))
        .unwrap_or(name)
}

/// Node's `posix.resolve` of one path, as its names.
fn resolved(path: &str) -> Vec<String> {
    let full = if path.starts_with('/') {
        path.to_owned()
    } else {
        let cwd = std::env::current_dir().unwrap_or_default();
        format!("{}/{path}", cwd.to_string_lossy())
    };
    normalize(&full)
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Node's `posix.relative`.
fn relative(from: &str, to: &str) -> String {
    let (from, to) = (resolved(from), resolved(to));
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..", from.len() - same);
    let down = to.iter().skip(same).map(String::as_str);
    up.chain(down).collect::<Vec<_>>().join("/")
}

/// The real path of `p`, or `p` itself when it has none (`realOr`).
pub(crate) fn real_or(p: &str) -> String {
    std::fs::canonicalize(p)
        .ok()
        .and_then(|r| r.into_os_string().into_string().ok())
        .unwrap_or_else(|| p.to_owned())
}

/// Where `p` really is (`realPlace`): its real path, or, for what is not there, the real place of its folder
/// joined with its name, and for a link to nothing the place it names.
pub fn real_place(p: &str) -> String {
    place(p, 40)
}

/// [`real_place`], through at most `links` links to nothing.
fn place(p: &str, links: u8) -> String {
    let text = |r: std::path::PathBuf| r.into_os_string().into_string().ok();
    if let Some(real) = std::fs::canonicalize(p).ok().and_then(text) {
        return real;
    }
    let folder = dirname(p);
    if folder == p {
        return p.to_owned();
    }
    let folder = place(folder, links);
    let to = std::fs::read_link(p).ok().and_then(text);
    match to.filter(|_| links > 0) {
        Some(to) if to.starts_with('/') => place(&join(&[&to]), links - 1),
        Some(to) => place(&join(&[&folder, &to]), links - 1),
        None => join(&[&folder, basename(p)]),
    }
}

/// The names the sandbox shows the folder or file `folder` under (`mountNames`): one for each mount of `args`
/// that puts a path onto itself and holds it, and the mount itself when it lies inside the folder, one spelling
/// for each. Paths are compared by their real places and by their parts. Nothing that no mount shows has a name.
pub fn mount_names(args: &[String], folder: &str) -> Vec<String> {
    let real = real_place(folder);
    let names = args.windows(3).filter_map(|mount| {
        let [flag, from, to] = mount else { return None };
        let binds = ["--bind", "--bind-try", "--ro-bind", "--ro-bind-try"];
        if from != to || !binds.contains(&flag.as_str()) {
            return None;
        }
        // As `real`: a path that is not on disk may still lie below a link.
        let shown = real_place(to);
        match Path::new(&real).strip_prefix(&shown) {
            Ok(rest) => Some(join(&[to, rest.to_str()?])),
            Err(_) => Path::new(&shown).starts_with(&real).then(|| join(&[to])),
        }
    });
    // `join` keeps a slash at the end, which is another spelling of the same name.
    unique(names.map(|name| name.trim_end_matches('/').to_owned()))
}

/// `p` without the slashes at its end and with `/` for every `\`; `/` for what is left empty.
fn trimmed(p: &str) -> String {
    let n = p.replace('\\', "/");
    let n = n.trim_end_matches('/');
    if n.is_empty() {
        "/".to_owned()
    } else {
        n.to_owned()
    }
}

/// Whether `p` is one of `mounted` or lies inside one. A mount of `/` covers everything (`pathCovered`).
pub fn path_covered<S: AsRef<str>>(p: &str, mounted: &[S]) -> bool {
    let n = trimmed(p);
    mounted.iter().any(|m| {
        let root = trimmed(m.as_ref());
        root == "/"
            || n == root
            || n.strip_prefix(&root)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// The host folder an absolute path needs visible inside bwrap: the folder that holds `resources` for a path of
/// an installed app, else the path's own folder. Never `/` (`bwrapExecRoot`).
pub fn bwrap_exec_root(abs_path: &str) -> Option<String> {
    let n = abs_path.replace('\\', "/");
    let n = n.trim_end_matches('/');
    if !n.starts_with('/') {
        return None;
    }
    if let Some(i) = n.find("/resources/").filter(|i| *i > 0) {
        return n.get(..i).map(str::to_owned);
    }
    let slash = n.rfind('/').filter(|i| *i > 0)?;
    n.get(..slash).map(str::to_owned)
}

/// The `--ro-bind-try` arguments for the absolute paths in `paths` that no folder of `mounted` covers, one per
/// folder (`bwrapHostBinds`). Each path is taken as text in one spelling, so what is mounted is what the covers
/// are named by: the kernel follows a link before a `..`, the text does not.
pub fn bwrap_host_binds<S: AsRef<str>, M: AsRef<str>>(paths: &[S], mounted: &[M]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for p in paths {
        let p = join(&[&p.as_ref().replace('\\', "/")]);
        if path_covered(&p, mounted) {
            continue;
        }
        let Some(root) = bwrap_exec_root(&p) else {
            continue;
        };
        if !seen.contains(&root) && !path_covered(&root, mounted) {
            seen.push(root);
        }
    }
    seen.into_iter()
        .flat_map(|root| ["--ro-bind-try".to_owned(), root.clone(), root])
        .collect()
}

/// The folders LUCID runs from (`installFolders`).
///
/// `copy`, a runtime copy, whole; for an installed app the whole app (`<app>/resources/repo`), with the
/// `AppImage` file it runs from; else `repo_root`, and the bundled runtimes when `bun_bin` is in the folder beside
/// it. And the real place of a linked `node_modules`. An app folder that holds `home` is never taken whole.
pub fn install_folders(
    repo_root: &str,
    bun_bin: Option<&str>,
    copy: Option<&str>,
    env: &Env,
    home: &str,
) -> Vec<String> {
    let beside = dirname(repo_root);
    let app = dirname(beside);
    let installed = basename(repo_root) == "repo"
        && basename(beside).to_lowercase() == "resources"
        && Path::new(&join(&[beside, "runtimes"])).exists()
        && !path_covered(&real_or(home), &[real_or(app)]);
    let mut roots = vec![
        copy.unwrap_or(if installed { app } else { repo_root })
            .to_owned(),
    ];
    if let Some(bun) = bun_bin.filter(|b| !b.is_empty())
        && copy.is_none()
        && !installed
        && dirname(dirname(bun)) == beside
    {
        roots.push(dirname(bun).to_owned());
    }
    let set = |name: &str| env.get(name).filter(|v| !v.is_empty());
    if let (Some(image), Some(dir)) = (set("APPIMAGE"), set("APPDIR"))
        && path_covered(repo_root, &[dir])
        && Path::new(image).exists()
    {
        roots.push(image.clone());
    }
    let linked = [
        repo_root.to_owned(),
        join(&[repo_root, "node_modules"]),
        join(&[repo_root, "desktop", "node_modules"]),
    ];
    for p in linked {
        // desktop/node_modules is optional.
        let Some(real) = std::fs::canonicalize(&p)
            .ok()
            .and_then(|r| r.into_os_string().into_string().ok())
        else {
            continue;
        };
        if !path_covered(&real, &roots) {
            roots.push(real);
        }
    }
    roots
}

/// Where `root` can be reached through the mount of `folder`, when it lies inside it (`pathThrough`). `folder`
/// itself is not an answer.
fn path_through(folder: &str, root: &str) -> Option<String> {
    let rel = relative(&real_place(folder), &real_place(root));
    let first = rel.split(['\\', '/']).next().unwrap_or("");
    if rel.is_empty() || first == ".." || rel.starts_with('/') {
        return None;
    }
    Some(join(&[folder, &rel]))
}

/// The folders between `folder` and `path`, the outer one first (`between`).
fn between(folder: &str, path: &str) -> Vec<String> {
    let rel = relative(folder, path);
    let parts: Vec<&str> = rel.split(['\\', '/']).collect();
    (1..parts.len())
        .map(|n| {
            let mut all = vec![folder];
            all.extend(parts.iter().take(n));
            join(&all)
        })
        .collect()
}

/// `items` without repeats, the first of each kept in its place.
pub(crate) fn unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// Paths of LUCID's folders at one step of a plan (`OwnFolders`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OwnFolders {
    /// The paths that are read-only.
    pub(crate) roots: Vec<String>,
    /// The folders on the way to them, which stay writable and keep their place and name.
    pub(crate) above: Vec<String>,
}

/// The paths of LUCID's folders that stay read-only, in two steps: after the home folder, which may hold them,
/// and again after the workspace, for one that lies inside it (`readOnlyRoots`). A workspace inside one of them,
/// or the same, stays writable. The folders on the way to each of `extra` keep their place and name too.
pub(crate) fn read_only_roots(
    install_roots: &[String],
    home: &str,
    workspace: &str,
    extra: &[String],
) -> (OwnFolders, OwnFolders) {
    let through =
        |folder: &str| unique(install_roots.iter().filter_map(|r| path_through(folder, r)));
    let above = |folder: &str| {
        let kept = extra
            .iter()
            .filter_map(|d| path_through(folder, &real_place(d)));
        unique(
            through(folder)
                .into_iter()
                .chain(kept)
                .flat_map(|p| between(folder, &p)),
        )
    };
    // A name that is a link inside the home folder is seen there already, and leads to the real folder.
    let named = install_roots
        .iter()
        .filter(|r| real_or(r) == **r || !path_covered(r, &[home]))
        .cloned();
    let real = install_roots.iter().map(|r| real_or(r));
    let after_home = OwnFolders {
        roots: unique(named.chain(real).chain(through(home))),
        above: above(home),
    };
    let after_workspace = OwnFolders {
        roots: through(workspace),
        above: above(workspace),
    };
    (after_home, after_workspace)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_functions_answer_as_node_does() {
        assert_eq!(join(&["/a", "b/../c", ""]), "/a/c");
        assert_eq!(join(&["/a/", "/b/"]), "/a/b/");
        assert_eq!(join(&["", ""]), ".");
        assert_eq!(dirname("/a/b"), "/a");
        assert_eq!(dirname("/a/b/"), "/a");
        assert_eq!(dirname("/a"), "/");
        assert_eq!(dirname("/"), "/");
        assert_eq!(dirname("//a"), "//");
        assert_eq!(dirname("a"), ".");
        assert_eq!(dirname("a/b"), "a");
        assert_eq!(dirname(""), ".");
        assert_eq!(basename("/a/repo/"), "repo");
        assert_eq!(basename("repo"), "repo");
        assert_eq!(basename("/"), "");
        assert_eq!(relative("/a/b", "/a/b/c/d"), "c/d");
        assert_eq!(relative("/a/b", "/a/c"), "../c");
        assert_eq!(relative("/a/b/", "/a/b"), "");
        assert_eq!(relative("/", "/a"), "a");
        assert_eq!(relative("/a/b", "/"), "../..");
    }

    // From harness/runs/sandbox_exec.test.ts.
    #[test]
    fn bwrap_exec_root_of_a_packaged_path_is_the_install_prefix_not_all_of_opt() {
        let omp = "/opt/LucidAgentIDE/resources/repo/node_modules/.bin/omp";
        assert_eq!(bwrap_exec_root(omp).as_deref(), Some("/opt/LucidAgentIDE"));
        assert_eq!(bwrap_exec_root("/opt/omp").as_deref(), Some("/opt"));
        assert_eq!(bwrap_exec_root("omp"), None);
        assert_eq!(bwrap_exec_root("/"), None);
    }

    #[test]
    fn a_path_already_under_home_or_usr_needs_no_extra_bind() {
        assert!(path_covered("/home/u/.bun/bin/omp", &["/home/u", "/usr"]));
        assert!(!path_covered("/home/user2", &["/home/u"]));
        assert!(path_covered("/anything", &["/"]));
        let none: Vec<String> = Vec::new();
        assert_eq!(
            bwrap_host_binds(
                &["/home/u/.bun/bin/omp", "/usr/bin/bun"],
                &["/home/u", "/usr"]
            ),
            none
        );
    }

    #[cfg(unix)]
    struct Scratch(String);

    #[cfg(unix)]
    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("lucid-cli-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("scratch folder");
            Self(real_or(&dir.to_string_lossy()))
        }

        fn dir(&self, rel: &str) -> String {
            let p = join(&[&self.0, rel]);
            std::fs::create_dir_all(&p).expect("folder");
            p
        }
    }

    #[cfg(unix)]
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn lucids_folders_are_named_a_linked_checkout_by_both_places_bundled_runtimes_beside_the_repo_a_copy_whole()
     {
        use std::os::unix::fs::symlink;
        let root = Scratch::new("install");
        let (repo, packages) = (root.dir("res/repo"), root.dir("packages"));
        let runtimes = root.dir("res/runtimes");
        let link = join(&[&root.0, "link"]);
        symlink(&packages, join(&[&repo, "node_modules"])).expect("link");
        symlink(&repo, &link).expect("link");
        let env = Env::new();
        let folders = |repo: &str, bun: Option<&str>, copy: Option<&str>| {
            install_folders(repo, bun, copy, &env, "/home/u")
        };
        let bun = join(&[&runtimes, "bun"]);
        assert_eq!(folders(&repo, None, None), [repo.clone(), packages.clone()]);
        assert_eq!(
            folders(&repo, Some(&bun), None),
            [repo.clone(), runtimes, packages.clone()]
        );
        // The user's own bun is his.
        assert_eq!(
            folders(&repo, Some("/home/u/.bun/bin/bun"), None),
            [repo.clone(), packages.clone()]
        );
        assert_eq!(
            folders(&link, None, None),
            [link.clone(), repo.clone(), packages.clone()]
        );
        let res = join(&[&root.0, "res"]);
        assert_eq!(folders(&repo, Some(&bun), Some(&res)), [res, packages]);
    }

    #[cfg(unix)]
    #[test]
    fn an_installed_app_is_taken_whole_with_its_appimage_file_unless_it_holds_the_home_folder() {
        let root = Scratch::new("installed");
        let repo = root.dir("App/resources/repo");
        root.dir("App/resources/runtimes");
        let app = join(&[&root.0, "App"]);
        let image = join(&[&root.0, "Lucid.AppImage"]);
        std::fs::write(&image, "").expect("file");
        let bun = join(&[&app, "resources/runtimes/bun"]);
        let mut env = Env::new();
        assert_eq!(
            install_folders(&repo, Some(&bun), None, &env, "/home/u"),
            [app.as_str()]
        );
        env.insert("APPIMAGE".to_owned(), image.clone());
        env.insert("APPDIR".to_owned(), app.clone());
        assert_eq!(
            install_folders(&repo, Some(&bun), None, &env, "/home/u"),
            [app.clone(), image]
        );
        // The home folder inside the app folder: the repo and the runtimes, not the whole app.
        let home = root.dir("App/home");
        assert_eq!(
            install_folders(&repo, Some(&bun), None, &Env::new(), &home),
            [repo, join(&[&app, "resources/runtimes"])]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_reached_through_a_linked_home_or_workspace_is_named_by_that_path_too() {
        use std::os::unix::fs::symlink;
        let root = Scratch::new("linked");
        let real_home = root.dir("disk/u");
        let repo = root.dir("disk/u/src/lucid");
        let home = join(&[&root.0, "home"]);
        symlink(&real_home, &home).expect("link");
        let ws = root.dir("ws");
        let (after_home, after_ws) = read_only_roots(std::slice::from_ref(&repo), &home, &ws, &[]);
        let through = join(&[&home, "src/lucid"]);
        assert_eq!(after_home.roots, [repo.clone(), through]);
        assert_eq!(after_home.above, [join(&[&home, "src"])]);
        assert_eq!(after_ws, OwnFolders::default());
        // A workspace that holds the folder names it again, after its own mount.
        let (_, after_ws) = read_only_roots(std::slice::from_ref(&repo), &home, &real_home, &[]);
        assert_eq!(after_ws.roots, [repo]);
        assert_eq!(after_ws.above, [join(&[&real_home, "src"])]);
    }
}
