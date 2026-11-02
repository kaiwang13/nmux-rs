//! The rules a test holds rather than memory: `test/unit/no-sigkill.test.js` and the guard of `platform-seam.test.js`.
//! Nothing here ever force-kills anything, and only `nmux-platform` asks which OS this is.

use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// Every file under `dir`, except build output.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if name != "target" && name != ".git" && name != "node_modules" {
                walk(&path, out);
            }
        } else {
            out.push(path);
        }
    }
}

fn files(under: &[&str]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in under {
        walk(&root().join(dir), &mut out);
    }
    out
}

/// The text of `path` with `//` comments kept: the ban covers them too.
fn text(path: &Path) -> String {
    String::from_utf8_lossy(&fs::read(path).unwrap_or_default()).into_owned()
}

#[test]
fn the_strongest_signal_is_never_named() {
    let forbidden = ["SIG", "KILL"].concat();
    let me = Path::new(file!()).file_name().unwrap().to_owned();
    let offenders: Vec<_> = files(&["crates", "tools", "shell", "docs"])
        .into_iter()
        .filter(|p| p.file_name() != Some(me.as_os_str()))
        .filter(|p| text(p).contains(&forbidden))
        .collect();
    assert_eq!(offenders, Vec::<PathBuf>::new());
}

#[test]
fn only_the_platform_crate_asks_which_os_this_is() {
    let marker = ["target", "_os"].concat();
    let platform = root().join("crates").join("nmux-platform");
    let me = Path::new(file!()).file_name().unwrap().to_owned();
    let offenders: Vec<_> = files(&["crates"])
        .into_iter()
        .filter(|p| !p.starts_with(&platform) && p.file_name() != Some(me.as_os_str()))
        .filter(|p| p.extension().is_some_and(|e| e == "rs" || e == "toml"))
        .filter(|p| text(p).contains(&marker))
        .collect();
    assert_eq!(offenders, Vec::<PathBuf>::new());
}

#[test]
fn unsafe_lives_in_the_platform_crate_only() {
    let platform = root().join("crates").join("nmux-platform");
    let words = [["unsafe", " {"].concat(), ["unsafe", " fn"].concat(), ["unsafe", " impl"].concat()];
    let me = Path::new(file!()).file_name().unwrap().to_owned();
    let offenders: Vec<_> = files(&["crates"])
        .into_iter()
        .filter(|p| !p.starts_with(&platform) && p.file_name() != Some(me.as_os_str()))
        .filter(|p| p.extension().is_some_and(|e| e == "rs"))
        .filter(|p| {
            let t = text(p);
            words.iter().any(|w| t.contains(w.as_str()))
        })
        .collect();
    assert_eq!(offenders, Vec::<PathBuf>::new());
}
