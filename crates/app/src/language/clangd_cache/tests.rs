use super::{
    CacheError, CachedEntry, MANIFEST_FILE, PAYLOAD_FILE, SourceKind, default_cache_root,
    fs_ops::{atomic_write_bytes, is_valid_sha256_hex},
    list_cached, prune_cache, remove_entry, store_file, validate_version,
    validation::MAX_VERSION_LEN,
    verify_cached,
};
use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
};

fn write_source(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, bytes).expect("write source fixture");
    path
}

fn set_last_used(entry: &CachedEntry, last_used: u64) {
    let mut manifest = entry.manifest.clone();
    manifest.last_used = last_used;
    let bytes = serde_json::to_vec_pretty(&manifest).expect("serialize manifest");
    atomic_write_bytes(&entry.dir.join(MANIFEST_FILE), &bytes).expect("update manifest");
}

#[test]
fn store_verify_and_list_newest_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache = tmp.path().join("tool-cache");
    let src_dir = tmp.path().join("src");
    fs::create_dir_all(&src_dir).expect("create src");

    let v18 = write_source(&src_dir, "clangd-18.zip", b"clangd-18.1.3-payload");
    let v19_rc = write_source(&src_dir, "clangd-19-rc.zip", b"clangd-19.1.0-rc1-payload");
    let v19 = write_source(&src_dir, "clangd-19.zip", b"clangd-19.1.0-payload");
    let v9 = write_source(&src_dir, "clangd-9.zip", b"clangd-9.0.1-payload");

    let stored = store_file(
        &cache,
        "clangd",
        "x86_64",
        "18.1.3",
        SourceKind::OfficialZip,
        &v18,
    )
    .expect("store 18.1.3");
    assert_eq!(stored.manifest.tool, "clangd");
    assert_eq!(stored.manifest.arch, "x86_64");
    assert_eq!(stored.manifest.version, "18.1.3");
    assert_eq!(stored.manifest.source_kind, SourceKind::OfficialZip);
    assert_eq!(stored.manifest.total_bytes, b"clangd-18.1.3-payload".len() as u64);
    assert!(is_valid_sha256_hex(&stored.manifest.sha256));
    assert_eq!(
        stored.dir,
        cache.join("clangd").join("x86_64").join("18.1.3")
    );
    assert_eq!(stored.payload_path, stored.dir.join(PAYLOAD_FILE));

    let manifest_json = fs::read_to_string(stored.dir.join(MANIFEST_FILE)).expect("read manifest");
    assert!(manifest_json.contains("\"official-zip\""));
    assert!(manifest_json.contains("\"last_used\""));

    store_file(
        &cache,
        "clangd",
        "x86_64",
        "19.1.0-rc1",
        SourceKind::Download,
        &v19_rc,
    )
    .expect("store 19.1.0-rc1");
    store_file(
        &cache,
        "clangd",
        "x86_64",
        "19.1.0",
        SourceKind::LocalImport,
        &v19,
    )
    .expect("store 19.1.0");
    store_file(
        &cache,
        "clangd",
        "x86_64",
        "9.0.1",
        SourceKind::LocalImport,
        &v9,
    )
    .expect("store 9.0.1");

    // Verify returns the valid entry and preserves payload bytes.
    let verified = verify_cached(&cache, "clangd", "x86_64", "18.1.3")
        .expect("verify ok")
        .expect("entry present");
    assert_eq!(
        fs::read(&verified.payload_path).expect("read payload"),
        b"clangd-18.1.3-payload"
    );
    assert!(verified.manifest.last_used >= stored.manifest.last_used);

    // Missing version returns Ok(None).
    assert!(
        verify_cached(&cache, "clangd", "x86_64", "20.0.0")
            .expect("verify missing")
            .is_none()
    );

    // list_cached sorts newest version first (numeric + SemVer prerelease aware).
    let versions: Vec<String> = list_cached(&cache, "clangd", "x86_64")
        .expect("list ok")
        .into_iter()
        .map(|e| e.manifest.version)
        .collect();
    assert_eq!(versions, vec!["19.1.0", "19.1.0-rc1", "18.1.3", "9.0.1"]);

    // Other arch/tool is empty.
    assert!(list_cached(&cache, "clangd", "aarch64").expect("list empty").is_empty());
    assert!(list_cached(&cache, "ctags", "x86_64").expect("list empty").is_empty());
}

#[test]
fn corrupt_payload_and_manifest_are_auto_removed() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache = tmp.path().join("tool-cache");
    let src = write_source(tmp.path(), "ctags.bin", b"0123456789abcdef");

    let entry = store_file(
        &cache,
        "ctags",
        "aarch64",
        "6.1.0",
        SourceKind::Download,
        &src,
    )
    .expect("store ok");

    // Flip a byte while preserving file length so only SHA-256 catches it.
    fs::write(&entry.payload_path, b"X123456789abcdef").expect("corrupt payload");
    let result = verify_cached(&cache, "ctags", "aarch64", "6.1.0").expect("verify graceful");
    assert!(result.is_none());
    assert!(!entry.dir.exists(), "corrupt entry directory should be deleted");

    // Corrupt manifest JSON should also be removed gracefully.
    let entry2 = store_file(
        &cache,
        "jdtls",
        "x86_64",
        "1.43.0",
        SourceKind::LocalImport,
        &src,
    )
    .expect("store jdtls");
    fs::write(entry2.dir.join(MANIFEST_FILE), b"{not-json").expect("corrupt manifest");
    let result2 = verify_cached(&cache, "jdtls", "x86_64", "1.43.0").expect("verify graceful");
    assert!(result2.is_none());
    assert!(!entry2.dir.exists(), "bad manifest entry should be deleted");

    // Truncated payload (size mismatch) should also be removed.
    let entry3 = store_file(
        &cache,
        "clangd",
        "aarch64",
        "19.1.0",
        SourceKind::OfficialZip,
        &src,
    )
    .expect("store truncated test");
    fs::write(&entry3.payload_path, b"short").expect("truncate payload");
    assert!(
        verify_cached(&cache, "clangd", "aarch64", "19.1.0")
            .expect("verify graceful")
            .is_none()
    );
    assert!(!entry3.dir.exists());
}

#[test]
fn rejects_invalid_tools_arches_versions_and_path_traversal() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache = tmp.path().join("tool-cache");
    let src = write_source(tmp.path(), "bundle.bin", b"data");

    for bad_tool in ["", "rust-analyzer", "../clangd", "CLANGD", "clangd/sub", "rm"] {
        assert!(
            matches!(
                store_file(&cache, bad_tool, "x86_64", "1.0.0", SourceKind::LocalImport, &src),
                Err(CacheError::InvalidTool(_))
            ),
            "expected InvalidTool for {bad_tool:?}"
        );
    }

    for bad_arch in ["", "x86", "amd64", "arm64", "../x86_64", "X86_64"] {
        assert!(
            matches!(
                store_file(&cache, "clangd", bad_arch, "1.0.0", SourceKind::LocalImport, &src),
                Err(CacheError::InvalidArch(_))
            ),
            "expected InvalidArch for {bad_arch:?}"
        );
    }

    for bad_version in [
        "",
        ".",
        "..",
        "../18.1.3",
        "18.1.3/../../evil",
        "18.1.3\\evil",
        "18..1",
        "18.1.3.",
        ".18.1.3",
        "-18.1.3",
        "18.1.3:stream",
        "18.1.3 beta",
        "18.1.3\0",
        "CON",
        "nul.1",
    ] {
        assert!(
            matches!(
                store_file(&cache, "clangd", "x86_64", bad_version, SourceKind::LocalImport, &src),
                Err(CacheError::InvalidVersion(_))
            ),
            "expected InvalidVersion for {bad_version:?}"
        );
    }

    // Valid complex versions are accepted.
    for ok_version in ["18.1.3", "19.1.0-rc1", "v6.1.0", "20250101+g123_abc"] {
        assert!(validate_version(ok_version).is_ok(), "should accept {ok_version:?}");
    }

    // Overlong version is rejected.
    let too_long = "1".repeat(MAX_VERSION_LEN + 1);
    assert!(matches!(
        validate_version(&too_long),
        Err(CacheError::InvalidVersion(_))
    ));

    // SourceKind round-trip and rejection.
    assert_eq!(SourceKind::from_str("official-zip").expect("ok"), SourceKind::OfficialZip);
    assert_eq!(SourceKind::from_str("local-import").expect("ok"), SourceKind::LocalImport);
    assert_eq!(SourceKind::from_str("download").expect("ok"), SourceKind::Download);
    assert!(matches!(
        SourceKind::from_str("unknown"),
        Err(CacheError::InvalidSourceKind(_))
    ));

    // Directory passed as source file is rejected.
    assert!(matches!(
        store_file(&cache, "clangd", "x86_64", "18.1.3", SourceKind::LocalImport, tmp.path()),
        Err(CacheError::InvalidSourceFile(_))
    ));
}

#[test]
fn prune_cache_evicts_lru_and_keeps_recent_under_budget() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache = tmp.path().join("tool-cache");

    // Three 100-byte bundles (total 300 bytes), budget 200 bytes.
    let payload_a = write_source(tmp.path(), "a.bin", &[b'a'; 100]);
    let payload_b = write_source(tmp.path(), "b.bin", &[b'b'; 100]);
    let payload_c = write_source(tmp.path(), "c.bin", &[b'c'; 100]);

    let e_old = store_file(&cache, "clangd", "x86_64", "17.0.0", SourceKind::Download, &payload_a)
        .expect("store 17");
    let e_mid = store_file(&cache, "clangd", "x86_64", "18.0.0", SourceKind::Download, &payload_b)
        .expect("store 18");
    let e_new = store_file(&cache, "ctags", "aarch64", "6.1.0", SourceKind::LocalImport, &payload_c)
        .expect("store ctags");

    // Make 18.0.0 the OLDEST used, 17.0.0 the MOST recently used, and ctags middle.
    set_last_used(&e_mid, 100);
    set_last_used(&e_new, 200);
    set_last_used(&e_old, 300);

    let report = prune_cache(&cache, 200).expect("prune ok");
    assert_eq!(report.evicted_entries, 1);
    assert_eq!(report.evicted_bytes, 100);
    assert_eq!(report.remaining_bytes, 200);

    assert!(!e_mid.dir.exists(), "LRU entry (18.0.0) should be evicted");
    assert!(e_old.dir.exists(), "most recently used entry (17.0.0) should stay");
    assert!(e_new.dir.exists(), "second most recently used entry (ctags) should stay");

    // Also confirm a corrupt leftover entry is evicted before valid entries.
    let corrupt_dir = cache.join("jdtls").join("x86_64").join("1.0.0");
    fs::create_dir_all(&corrupt_dir).expect("create corrupt dir");
    fs::write(corrupt_dir.join(PAYLOAD_FILE), vec![0u8; 50]).expect("write stray payload");

    let report2 = prune_cache(&cache, 200).expect("prune corrupt");
    assert_eq!(report2.evicted_entries, 1);
    assert_eq!(report2.evicted_bytes, 50);
    assert_eq!(report2.remaining_bytes, 200);
    assert!(!corrupt_dir.exists());
    assert!(e_old.dir.exists());
    assert!(e_new.dir.exists());

    // Pruning down to 0 removes everything and cleans empty dirs.
    let report3 = prune_cache(&cache, 0).expect("prune all");
    assert_eq!(report3.evicted_entries, 2);
    assert_eq!(report3.remaining_bytes, 0);
    assert!(!cache.join("clangd").exists());
    assert!(!cache.join("ctags").exists());
}

#[test]
fn remove_entry_and_default_cache_root_work() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache = tmp.path().join("tool-cache");
    let src = write_source(tmp.path(), "bundle.bin", b"payload-data");

    store_file(&cache, "clangd", "x86_64", "19.1.0", SourceKind::OfficialZip, &src)
        .expect("store ok");
    assert!(remove_entry(&cache, "clangd", "x86_64", "19.1.0").expect("remove true"));
    assert!(!remove_entry(&cache, "clangd", "x86_64", "19.1.0").expect("remove false"));
    assert!(!cache.join("clangd").exists());

    let default_root = default_cache_root().expect("default root");
    assert!(default_root.ends_with("tool-cache"));
}

#[test]
fn no_temp_files_left_after_store() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache = tmp.path().join("tool-cache");
    let src = write_source(tmp.path(), "bundle.bin", b"clean-atomic-write");

    let entry = store_file(&cache, "clangd", "x86_64", "19.1.0", SourceKind::Download, &src)
        .expect("store ok");
    let mut names: Vec<String> = fs::read_dir(&entry.dir)
        .expect("read entry dir")
        .map(|e| e.expect("dir entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec![MANIFEST_FILE, PAYLOAD_FILE]);

    let arch_names: Vec<String> = fs::read_dir(cache.join("clangd").join("x86_64"))
        .expect("read arch dir")
        .map(|e| e.expect("arch entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(arch_names, vec!["19.1.0"]);
}

#[test]
fn supports_noarch_and_atomically_replaces_existing_entry() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let cache = tmp.path().join("tool-cache");
    let src1 = write_source(tmp.path(), "jdtls-v1.tar.gz", b"jdtls-old-payload");
    let src2 = write_source(tmp.path(), "jdtls-v2.tar.gz", b"jdtls-new-payload-bytes");

    let first = store_file(
        &cache,
        "jdtls",
        "noarch",
        "1.45.0",
        SourceKind::OfficialZip,
        &src1,
    )
    .expect("store noarch v1");
    assert_eq!(first.manifest.arch, "noarch");

    let second = store_file(
        &cache,
        "jdtls",
        "noarch",
        "1.45.0",
        SourceKind::OfficialZip,
        &src2,
    )
    .expect("replace noarch v1");
    assert_eq!(second.manifest.total_bytes, b"jdtls-new-payload-bytes".len() as u64);
    assert_eq!(
        fs::read(&second.payload_path).expect("read replaced payload"),
        b"jdtls-new-payload-bytes"
    );
    let verified = verify_cached(&cache, "jdtls", "noarch", "1.45.0")
        .expect("verify ok")
        .expect("entry present");
    assert_eq!(verified.manifest.sha256, second.manifest.sha256);

    let arch_names: Vec<String> = fs::read_dir(cache.join("jdtls").join("noarch"))
        .expect("read noarch dir")
        .map(|e| e.expect("arch entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(arch_names, vec!["1.45.0"]);
}
