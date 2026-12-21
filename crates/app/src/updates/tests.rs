//! All fixtures are local. No network, credential lookup or executable launch.
use super::*;
use hyper::StatusCode;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};

const DATA: &[u8] = b"not an executable";
const TAG: &str = "v99.10.2";

fn response(tag: &str, bytes: &[u8]) -> Value {
    let name = installer_name(tag.strip_prefix('v').unwrap_or(tag));
    json!({
        "draft":false,
        "prerelease":false,
        "tag_name":tag,
        "html_url":format!("{RELEASES}/tag/{tag}"),
        "assets":[{
            "state":"uploaded",
            "name":name,
            "size":bytes.len(),
            "digest":format!("sha256:{:x}",Sha256::digest(bytes)),
            "browser_download_url":format!("{RELEASES}/download/{tag}/{name}")
        }]
    })
}
fn parse(v: Value) -> Result<Option<Release>, String> {
    parse_release(&serde_json::to_vec(&v).unwrap())
}
fn sample() -> Release {
    parse(response(TAG, DATA)).unwrap().unwrap()
}

#[test]
fn comparable_stable_release_is_required_before_reporting_up_to_date() {
    for tag in ["99.10.2", TAG] {
        let release = parse(response(tag, DATA)).unwrap().unwrap();
        assert_eq!(release.version, "99.10.2");
        assert_eq!(release.tag(), tag);
        assert_eq!(release.installer_name(), "ForgeTerm-Setup-99.10.2-x64.exe");
        assert_eq!(release.size, DATA.len() as u64);
        assert_eq!(
            release.available(),
            cfg!(all(windows, target_arch = "x86_64"))
        );
    }
    assert!(
        parse(response(env!("CARGO_PKG_VERSION"), DATA))
            .unwrap()
            .is_none()
    );
    assert!(parse(response("v0.0.0", DATA)).unwrap().is_none());
    for tag in [
        "v1",
        "v1.2",
        "v01.2.3",
        "v9.0.0-alpha",
        "1.2.3+metadata",
        "v2.0.0/../../x",
        " 3.1.0",
        "--repo",
    ] {
        assert!(parse(response(tag, DATA)).is_err(), "{tag}");
    }
    for field in ["draft", "prerelease"] {
        let mut v = response(TAG, DATA);
        v[field] = json!(true);
        assert!(parse(v).is_err());
    }
    assert!(parse_release(&vec![b' '; META_LIMIT + 1]).is_err());
    assert!(
        network::status(StatusCode::NOT_FOUND)
            .unwrap_err()
            .contains("私有")
    );
    assert!(network::status(StatusCode::FOUND).is_err());
    assert!(network::status(StatusCode::TOO_MANY_REQUESTS).is_err());
}

#[test]
fn forged_repository_ambiguous_assets_bad_size_and_missing_digest_fail_closed() {
    let mut other = response(TAG, DATA);
    other["html_url"] = json!("https://github.com/attacker/Orion-Forge/releases/tag/v99.10.2");
    assert!(parse(other).is_err());
    for (field, value) in [
        ("name", json!("../evil.exe")),
        ("size", json!(INSTALL_LIMIT + 1)),
        ("size", json!(0)),
        ("digest", Value::Null),
        ("digest", json!("sha256:1234")),
        (
            "browser_download_url",
            json!(
                "http://github.com/Gary-KU/Orion-Forge/releases/download/v99.10.2/ForgeTerm-Setup-99.10.2-x64.exe"
            ),
        ),
        (
            "browser_download_url",
            json!("https://github.com.example.org/download"),
        ),
        ("state", json!("open")),
    ] {
        let mut v = response(TAG, DATA);
        v["assets"][0][field] = value;
        let release = parse(v).unwrap().unwrap();
        assert!(
            release.package().is_err() && !release.available(),
            "{field}"
        );
    }
    let mut v = response(TAG, DATA);
    let clone = v["assets"][0].clone();
    v["assets"].as_array_mut().unwrap().push(clone);
    assert!(parse(v).unwrap().unwrap().package().is_err());
}

#[test]
fn redirect_is_limited_to_a_release_blob_with_a_signed_query() {
    let valid = "https://release-assets.githubusercontent.com/github-production-release-asset/123/01234567-89ab-cdef-0123-456789abcdef?sig=example";
    assert!(network::redirect(valid).is_ok());
    for bad in [
        valid.replace("https://", "http://"),
        valid.replace(".com/", ".com:443/"),
        valid.replace(".com/", ".com.evil.com/"),
        valid.replace(".com/", ".com@elsewhere/"),
        valid.replace("123/", "../"),
        valid.replace("123/", "123/%2e%2e/"),
        valid.replace("?sig=example", ""),
        format!("{valid}#x"),
    ] {
        assert!(network::redirect(&bad).is_err());
    }
}

#[test]
fn explicit_consent_and_integrity_precede_publishing_a_file() {
    let release = sample();
    assert!(download(&release, false, |_, _| panic!("no I/O without consent")).is_err());
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for bytes in [
        &DATA[..DATA.len() - 1],
        b"XXXXXXXXXXXXXXXXX".as_slice(),
        b"far too many bytes to accept".as_slice(),
    ] {
        assert!(receive(&release, &root, |_, _| {}, |sink| sink(bytes)).is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    }
    let mut observed = Vec::new();
    let path = receive(
        &release,
        &root,
        |n, total| observed.push((n, total)),
        |sink| {
            for part in DATA.chunks(3) {
                sink(part)?;
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(observed, [(0, release.size), (release.size, release.size)]);
    assert!(verify_download(&release, &path).is_ok());
    assert!(verified_for_launch(&release, &path).is_err());
    assert!(receive(&release, &root, |_, _| {}, |_| panic!("must not overwrite")).is_err());
    fs::write(&path, vec![0; DATA.len()]).unwrap();
    assert!(verify_download(&release, &path).is_err());
}

#[test]
fn publisher_signature_binds_repository_tag_name_size_and_digest() {
    // Ephemeral fixture key, never accepted by the production entry point.
    let rng = ring::rand::SystemRandom::new();
    let seed = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let key = Ed25519KeyPair::from_pkcs8(seed.as_ref()).unwrap();
    let mut hex = String::new();
    for b in key.public_key().as_ref() {
        use std::fmt::Write;
        write!(&mut hex, "{b:02x}").unwrap();
    }
    let public = &anchor(Some(&hex)).unwrap();
    assert!(anchor(None).is_err());
    assert!(anchor(Some("missing")).is_err());
    assert!(anchor(Some(&"00".repeat(32))).is_err());
    let release = sample();
    let mut message = format!(
        "FTU1\nGary-KU/Orion-Forge\n{TAG}\nForgeTerm-Setup-99.10.2-x64.exe\n{}\n",
        DATA.len()
    )
    .into_bytes();
    message.extend_from_slice(&Sha256::digest(DATA));
    let sig = key.sign(&message);
    assert!(verify_signature(&release, public, sig.as_ref()).is_ok());
    let mut metadata = response(TAG, DATA);
    let proof = format!("{}.sig", release.installer_name());
    metadata["assets"].as_array_mut().unwrap().push(json!({
        "name":proof,
        "state":"uploaded",
        "size":64,
        "digest":format!("sha256:{:x}",Sha256::digest(sig.as_ref())),
        "browser_download_url":format!("{RELEASES}/download/{TAG}/{proof}")
    }));
    let signed = parse(metadata).unwrap().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .canonicalize()
        .unwrap()
        .join(signed.installer_name());
    fs::write(&path, DATA).unwrap();
    let pinned = verify_package(&signed, &path, sig.as_ref(), public).unwrap();
    #[cfg(windows)]
    assert!(fs::write(&path, b"replace").is_err());
    drop(pinned);
    assert!(verify_package(&signed, &path, &[0; 64], public).is_err());
    fs::write(&path, vec![0; DATA.len()]).unwrap();
    assert!(verify_package(&signed, &path, sig.as_ref(), public).is_err());
    for other in [response("v99.10.3", DATA), response(TAG, b"other")] {
        let other = parse(other).unwrap().unwrap();
        assert!(verify_signature(&other, public, sig.as_ref()).is_err());
    }
    assert!(verify_signature(&release, &[0; 32], sig.as_ref()).is_err());
}
