use forge_editor::Document;
use std::io::Write;
#[cfg(windows)]
use std::io::{Seek, SeekFrom};

#[test]
fn paged_text_is_never_overwritten() {
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(b"small").unwrap();
    let mut page = Document::load_page(f.path().to_owned(), 0).unwrap();
    page.insert("should not be written");
    page.delete();
    assert!(!page.dirty());
    assert!(page.save().is_err());
    assert_eq!(std::fs::read(f.path()).unwrap(), b"small");
}

#[cfg(windows)]
#[test]
#[ignore = "requires NTFS sparse-file support and fsutil"]
fn ten_gib_sparse_tail() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ten-gib.log");
    std::fs::File::create(&path).unwrap();
    let tool = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join("fsutil.exe");
    assert!(
        std::process::Command::new(tool)
            .args(["sparse", "setflag"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let mut file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.write_all(
        b"FIRST
",
    )
    .unwrap();
    file.seek(SeekFrom::Start(10 * 1024 * 1024 * 1024)).unwrap();
    file.write_all(
        "最后一页
"
        .as_bytes(),
    )
    .unwrap();
    drop(file);
    let start = std::time::Instant::now();
    let first = Document::open(&path).unwrap();
    assert_eq!(first.line(0), "FIRST");
    let (_, pages) = first.page().unwrap();
    let last = Document::load_page(path, pages - 1).unwrap();
    assert_eq!(last.line(0), "最后一页");
    println!(
        "{pages} blocks; first and last read in {:?}",
        start.elapsed()
    );
}
