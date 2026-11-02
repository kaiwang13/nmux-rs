//! `test/unit/runtime.test.js`

mod common;

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

use common::TempDir;
use nmux_platform::{RuntimeError, SUBDIRS, ensure_runtime, uid};

fn unsafe_dir(r: &Result<(), RuntimeError>) -> bool {
    matches!(r, Err(e) if e.code() == Some("RUNTIME_DIR_UNSAFE"))
}

#[test]
fn creates_the_runtime_root_and_its_subdirectories_with_mode_0700_idempotently() {
    let base = TempDir::new("nmuxt-");
    let root = base.path().join("rt");
    ensure_runtime(&root, uid()).unwrap();
    ensure_runtime(&root, uid()).unwrap();
    for dir in std::iter::once(root.clone()).chain(SUBDIRS.iter().map(|s| root.join(s))) {
        let st = fs::symlink_metadata(&dir).unwrap();
        assert!(st.is_dir(), "{}", dir.display());
        assert_eq!(st.mode() & 0o777, 0o700, "{}", dir.display());
    }
}

#[test]
fn refuses_a_symlinked_runtime_root() {
    let base = TempDir::new("nmuxt-");
    let real = base.path().join("real");
    fs::create_dir(&real).unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o700)).unwrap();
    let link = base.path().join("link");
    symlink(&real, &link).unwrap();
    assert!(unsafe_dir(&ensure_runtime(&link, uid())));
}

#[test]
fn refuses_a_pre_existing_root_with_a_loose_mode_and_a_regular_file() {
    let base = TempDir::new("nmuxt-");
    let loose = base.path().join("loose");
    fs::create_dir(&loose).unwrap();
    fs::set_permissions(&loose, fs::Permissions::from_mode(0o755)).unwrap();
    let r = ensure_runtime(&loose, uid());
    assert!(matches!(&r, Err(RuntimeError::Unsafe(m)) if m.ends_with("has mode 755, expected 700")), "{r:?}");
    let file = base.path().join("file");
    fs::write(&file, "").unwrap();
    assert!(unsafe_dir(&ensure_runtime(&file, uid())));
}

#[test]
fn refuses_a_symlinked_subdirectory() {
    let base = TempDir::new("nmuxt-");
    let root = base.path().join("rt");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    symlink(base.path(), root.join("locks")).unwrap();
    assert!(unsafe_dir(&ensure_runtime(&root, uid())));
}

#[test]
fn refuses_a_directory_owned_by_another_uid() {
    let r = ensure_runtime(std::path::Path::new("/"), uid());
    assert!(matches!(&r, Err(RuntimeError::Unsafe(m)) if m.contains("is owned by uid 0")), "{r:?}");
}
