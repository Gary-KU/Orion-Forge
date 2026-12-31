use super::{
    extract::Crc32,
    import_clangd_reader, import_clangd_zip,
    layout::detect_elf_arch,
    staging::prepare_staging_dir,
    test_support::{SyntheticEntry, build_zip, make_elf, temp_root},
    zip_format::{
        CD_SIG, EOCD_SIG, FLAG_DATA_DESCRIPTOR, FLAG_ENCRYPTED, LFH_SIG, MAX_ENTRIES,
        MAX_FILE_BYTES, METHOD_DEFLATE, METHOD_STORE, UNIX_FILE, UNIX_SYMLINK, find_eocd,
    },
};
use flate2::{Compression, write::DeflateEncoder};
use forge_remote::bundle::{Bundle, Manifest};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Write},
};

#[test]
fn imports_official_layout_store_and_deflate_and_matches_bundle_contract() {
    let root = temp_root("ok");
    let dest = root.join("tools").join("clangd-linux-x86_64");
    let elf = make_elf(62, 128);
    let zip = build_zip(&[
        SyntheticEntry::dir("clangd_20.1.8/"),
        SyntheticEntry::dir("clangd_20.1.8/bin/"),
        SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", elf.clone()),
        SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"Apache-2.0 WITH LLVM-exception".to_vec()),
        SyntheticEntry::dir("clangd_20.1.8/lib/"),
        SyntheticEntry::dir("clangd_20.1.8/lib/clang/"),
        SyntheticEntry::dir("clangd_20.1.8/lib/clang/20/"),
        SyntheticEntry::dir("clangd_20.1.8/lib/clang/20/include/"),
        SyntheticEntry::dir("clangd_20.1.8/lib/clang/20/include/cuda_wrappers/"),
        SyntheticEntry::deflate(
            "clangd_20.1.8/lib/clang/20/include/stdint.h",
            b"#pragma once\n".to_vec(),
        ),
        SyntheticEntry::deflate(
            "clangd_20.1.8/lib/clang/20/include/cuda_wrappers/new",
            b"// wrapper\n".to_vec(),
        ),
    ]);

    let info = import_clangd_reader(&mut Cursor::new(&zip), &dest, None).unwrap();
    assert_eq!(info.version, "20.1.8");
    assert_eq!(info.arch, "x86_64");
    assert_eq!(info.member_count, 4);
    assert_eq!(info.manifest_path, dest.join("manifest.json"));

    let manifest_bytes = fs::read(&info.manifest_path).unwrap();
    let manifest = Manifest::parse(&manifest_bytes).unwrap();
    assert_eq!(manifest.name, "clangd");
    assert_eq!(manifest.version, "20.1.8");
    assert_eq!(manifest.entry, "bin/clangd");
    assert_eq!(manifest.sha256, format!("{:x}", Sha256::digest(&elf)));

    let exe_dir = root.join("empty-exe");
    let bundle = Bundle::find(&root, &exe_dir, "clangd", "x86_64")
        .unwrap()
        .unwrap();
    assert_eq!(bundle.version, "20.1.8");
    let mut payload = Vec::new();
    bundle.snapshot(&mut payload).unwrap();
    assert_eq!(payload.len() as u64, info.total_bytes);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn imports_aarch64_and_allows_atomic_reimport_override() {
    let root = temp_root("reimport");
    let dest = root.join("tools").join("clangd-linux-aarch64");
    let make = |ver: &str| {
        let maj = ver.split('.').next().unwrap();
        build_zip(&[
            SyntheticEntry::deflate(&format!("clangd_{ver}/bin/clangd"), make_elf(183, 0)),
            SyntheticEntry::store(&format!("clangd_{ver}/LICENSE.TXT"), b"LLVM".to_vec()),
            SyntheticEntry::store(
                &format!("clangd_{ver}/lib/clang/{maj}/include/stddef.h"),
                b"typedef long ptrdiff_t;\n".to_vec(),
            ),
        ])
    };
    let first = import_clangd_reader(&mut Cursor::new(make("19.1.7")), &dest, None).unwrap();
    assert_eq!(first.arch, "aarch64");
    assert_eq!(first.version, "19.1.7");

    let second = import_clangd_reader(&mut Cursor::new(make("20.1.8")), &dest, None).unwrap();
    assert_eq!(second.arch, "aarch64");
    assert_eq!(second.version, "20.1.8");
    assert!(!dest.join("lib/clang/19/include/stddef.h").exists());
    assert!(dest.join("lib/clang/20/include/stddef.h").exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rejects_path_traversal_and_unexpected_files() {
    let root = temp_root("traversal");
    let dest = root.join("out");
    for bad_path in [
        "clangd_20.1.8/../evil.txt",
        "clangd_20.1.8/lib/clang/20/include/../../evil.h",
        "/etc/passwd",
        "clangd_20.1.8\\bin\\clangd",
        "clangd_20.1.8/bin/other",
        "clangd_20.1.8/lib/clang/20/include/CON.h",
        "clangd_20.1.8/lib/clang/19/include/wrong_major.h",
    ] {
        let zip = build_zip(&[
            SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
            SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
            SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/stdint.h", b"h".to_vec()),
            SyntheticEntry::store(bad_path, b"x".to_vec()),
        ]);
        assert!(
            import_clangd_reader(&mut Cursor::new(&zip), &dest, None).is_err(),
            "should reject {bad_path}"
        );
    }
    assert!(!dest.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rejects_symlink_entries() {
    let root = temp_root("symlink");
    let dest = root.join("out");
    let mut sym = SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/link.h", b"/etc/passwd".to_vec());
    sym.external_attr = (UNIX_SYMLINK | 0o777) << 16;
    let zip = build_zip(&[
        SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
        SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
        SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/stdint.h", b"h".to_vec()),
        sym,
    ]);
    let err = import_clangd_reader(&mut Cursor::new(&zip), &dest, None).unwrap_err();
    assert!(err.contains("符号链接"), "unexpected error: {err}");
    assert!(!dest.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rejects_zip_bomb_exceeding_single_file_limit() {
    let root = temp_root("bomb");
    let dest = root.join("out");

    let mut header_bomb = SyntheticEntry::deflate(
        "clangd_20.1.8/lib/clang/20/include/huge.h",
        b"small".to_vec(),
    );
    header_bomb.override_uncomp = Some((MAX_FILE_BYTES + 1) as u32);
    let zip_hdr = build_zip(&[
        SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
        SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
        header_bomb,
    ]);
    let err = import_clangd_reader(&mut Cursor::new(&zip_hdr), &dest, None).unwrap_err();
    assert!(err.contains("256 MiB"), "unexpected error: {err}");

    // Stream-level zip bomb: header lies (small uncomp_size) while DEFLATE emits > 256 MiB.
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
    let zeros = vec![0u8; 1024 * 1024];
    for _ in 0..257 {
        enc.write_all(&zeros).unwrap();
    }
    let bomb_deflated = enc.finish().unwrap();
    let entry_name = b"clangd_20.1.8/lib/clang/20/include/bomb.h";
    let mut bomb_zip = Vec::new();
    let mut cd = Vec::new();
    let mut append_raw = |name: &[u8], method: u16, comp: &[u8], crc: u32, uncomp: u32| {
        let offset = bomb_zip.len() as u32;
        bomb_zip.extend_from_slice(&LFH_SIG);
        bomb_zip.extend_from_slice(&20u16.to_le_bytes());
        bomb_zip.extend_from_slice(&FLAG_DATA_DESCRIPTOR.to_le_bytes());
        bomb_zip.extend_from_slice(&method.to_le_bytes());
        bomb_zip.extend_from_slice(&0u32.to_le_bytes());
        bomb_zip.extend_from_slice(&crc.to_le_bytes());
        bomb_zip.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        bomb_zip.extend_from_slice(&uncomp.to_le_bytes());
        bomb_zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        bomb_zip.extend_from_slice(&0u16.to_le_bytes());
        bomb_zip.extend_from_slice(name);
        bomb_zip.extend_from_slice(comp);

        cd.extend_from_slice(&CD_SIG);
        cd.extend_from_slice(&0x031Eu16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&FLAG_DATA_DESCRIPTOR.to_le_bytes());
        cd.extend_from_slice(&method.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        cd.extend_from_slice(&uncomp.to_le_bytes());
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&((UNIX_FILE | 0o644) << 16).to_le_bytes());
        cd.extend_from_slice(&offset.to_le_bytes());
        cd.extend_from_slice(name);
    };
    let elf = make_elf(62, 0);
    let mut c = Crc32::new();
    c.update(&elf);
    append_raw(b"clangd_20.1.8/bin/clangd", METHOD_STORE, &elf, c.finalize(), elf.len() as u32);
    let mut c = Crc32::new();
    c.update(b"LLVM");
    append_raw(b"clangd_20.1.8/LICENSE.TXT", METHOD_STORE, b"LLVM", c.finalize(), 4);
    append_raw(entry_name, METHOD_DEFLATE, &bomb_deflated, 0, 16);
    let cd_offset = bomb_zip.len() as u32;
    let cd_size = cd.len() as u32;
    bomb_zip.extend_from_slice(&cd);
    bomb_zip.extend_from_slice(&EOCD_SIG);
    bomb_zip.extend_from_slice(&0u32.to_le_bytes());
    bomb_zip.extend_from_slice(&3u16.to_le_bytes());
    bomb_zip.extend_from_slice(&3u16.to_le_bytes());
    bomb_zip.extend_from_slice(&cd_size.to_le_bytes());
    bomb_zip.extend_from_slice(&cd_offset.to_le_bytes());
    bomb_zip.extend_from_slice(&0u16.to_le_bytes());

    let err = import_clangd_reader(&mut Cursor::new(&bomb_zip), &dest, None).unwrap_err();
    assert!(err.contains("256 MiB"), "unexpected error: {err}");
    assert!(!dest.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rejects_bad_crc32() {
    let root = temp_root("crc");
    let dest = root.join("out");
    let mut bad = SyntheticEntry::deflate(
        "clangd_20.1.8/lib/clang/20/include/stdint.h",
        b"#pragma once\n".to_vec(),
    );
    bad.override_crc = Some(0xDEAD_BEEF);
    let zip = build_zip(&[
        SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
        SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
        bad,
    ]);
    let err = import_clangd_reader(&mut Cursor::new(&zip), &dest, None).unwrap_err();
    assert!(
        err.contains("校验失败") && err.contains("重新下载"),
        "unexpected error: {err}"
    );
    assert!(!err.contains("0x"), "should not expose raw hex CRC: {err}");
    assert!(!dest.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rejects_wrong_elf_arch_and_non_elf() {
    let root = temp_root("elf");
    let dest = root.join("out");
    for bin in [make_elf(40, 0), make_elf(3, 0), b"#!/bin/sh\necho hi\n".to_vec()] {
        let zip = build_zip(&[
            SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", bin),
            SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
            SyntheticEntry::store(
                "clangd_20.1.8/lib/clang/20/include/stdint.h",
                b"int x;\n".to_vec(),
            ),
        ]);
        assert!(import_clangd_reader(&mut Cursor::new(&zip), &dest, None).is_err());
    }
    assert!(!dest.exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rejects_zip64_extra_and_encrypted_entries() {
    let root = temp_root("zip64enc");
    let dest = root.join("out");
    let mut z64 = SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec());
    z64.extra = vec![0x01, 0x00, 0x00, 0x00]; // ZIP64 extra field tag
    let zip_z64 = build_zip(&[
        SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
        z64,
        SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/a.h", b"a".to_vec()),
    ]);
    let err = import_clangd_reader(&mut Cursor::new(&zip_z64), &dest, None).unwrap_err();
    assert!(err.contains("ZIP64"), "unexpected error: {err}");

    let mut enc = SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec());
    enc.flags = FLAG_ENCRYPTED;
    let zip_enc = build_zip(&[
        SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
        enc,
        SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/a.h", b"a".to_vec()),
    ]);
    let err = import_clangd_reader(&mut Cursor::new(&zip_enc), &dest, None).unwrap_err();
    assert!(err.contains("加密"), "unexpected error: {err}");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rejects_case_insensitive_duplicates_and_supports_file_api_with_override() {
    let root = temp_root("dupfile");
    let dest = root.join("tools").join("clangd-linux-x86_64");
    let dup_zip = build_zip(&[
        SyntheticEntry::deflate("clangd_20.1.8/bin/clangd", make_elf(62, 0)),
        SyntheticEntry::store("clangd_20.1.8/LICENSE.TXT", b"LLVM".to_vec()),
        SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/Foo.h", b"a".to_vec()),
        SyntheticEntry::store("clangd_20.1.8/lib/clang/20/include/foo.h", b"b".to_vec()),
    ]);
    let err = import_clangd_reader(&mut Cursor::new(&dup_zip), &dest, None).unwrap_err();
    assert!(err.contains("重复路径"), "unexpected error: {err}");

    let flat_zip = build_zip(&[
        SyntheticEntry::deflate("bin/clangd", make_elf(62, 0)),
        SyntheticEntry::store("LICENSE.TXT", b"LLVM".to_vec()),
        SyntheticEntry::store("lib/clang/20/include/stdint.h", b"h".to_vec()),
    ]);
    let zip_path = root.join("clangd-flat.zip");
    fs::write(&zip_path, &flat_zip).unwrap();
    assert!(import_clangd_zip(&zip_path, &dest, None).is_err());
    let info = import_clangd_zip(&zip_path, &dest, Some("20.1.8")).unwrap();
    assert_eq!(info.version, "20.1.8");
    assert_eq!(info.arch, "x86_64");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rejects_too_many_entries_in_eocd() {
    let mut eocd = Vec::new();
    eocd.extend_from_slice(&EOCD_SIG);
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd.extend_from_slice(&((MAX_ENTRIES + 1) as u16).to_le_bytes());
    eocd.extend_from_slice(&((MAX_ENTRIES + 1) as u16).to_le_bytes());
    eocd.extend_from_slice(&0u32.to_le_bytes());
    eocd.extend_from_slice(&0u32.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());

    let err = find_eocd(&mut Cursor::new(&eocd)).unwrap_err();
    assert!(err.contains("上限"), "unexpected error: {err}");
}

#[test]
fn cleans_stale_import_staging_and_backup_dirs() {
    let root = temp_root("stale-clean");
    let tools_dir = root.join("tools");
    let dest = tools_dir.join("clangd-linux-x86_64");
    let stale_staging = tools_dir.join(".clangd-import-staging-99999-1");
    let stale_backup = tools_dir.join(".clangd-import-backup-99999-2");
    let unrelated = tools_dir.join(".other-dir");
    fs::create_dir_all(&stale_staging).unwrap();
    fs::create_dir_all(&stale_backup).unwrap();
    fs::create_dir_all(&unrelated).unwrap();
    fs::write(stale_staging.join("leftover"), b"x").unwrap();

    let (parent, staging) = prepare_staging_dir(&dest).unwrap();
    assert_eq!(parent, tools_dir);
    assert!(staging.exists());
    assert!(!stale_staging.exists());
    assert!(!stale_backup.exists());
    assert!(unrelated.exists());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn error_messages_omit_raw_internal_details() {
    let err = find_eocd(&mut Cursor::new(&[0u8; 32])).unwrap_err();
    assert!(!err.contains("EOCD"), "should not leak EOCD: {err}");
    assert!(err.contains("重新下载"), "expected guidance: {err}");

    let err = detect_elf_arch(&make_elf(40, 0)).unwrap_err();
    assert!(
        !err.contains("e_machine"),
        "should not leak e_machine: {err}"
    );
    assert!(err.contains("x86_64") && err.contains("aarch64"), "{err}");
}
