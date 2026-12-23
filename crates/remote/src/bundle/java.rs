//! Linux Java kit. A single permission, version directory and receipt cover
//! both the JDK and the Eclipse plug-ins it will load.
use super::{
    BAD, DAMAGED, MANAGED, MARKER, Manifest, Member, UNSAFE, open_regular, ordinary_dir,
    read_manifest,
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
};

pub(super) const ENTRY: &str = "jdk/bin/java";
const LAUNCHER: &str = "jdtls/plugins/org.eclipse.equinox.launcher_";
const CORE: &str = "jdtls/plugins/org.eclipse.jdt.ls.core_";
const OSGI: &str = "jdtls/plugins/org.eclipse.osgi_";
const CONFIG: &str = "jdtls/config_linux/config.ini";
const REQUIRED: &[&str] = &[
    "SOURCES.txt",
    "jdtls/LICENSE",
    "jdtls/NOTICE",
    CONFIG,
    ENTRY,
    "jdk/bin/javac",
    "jdk/release",
    "jdk/legal/java.base/LICENSE",
    "jdk/lib/modules",
    "jdk/lib/server/libjvm.so",
    "jdk/lib/libjli.so",
    "jdk/lib/jspawnhelper",
    "jdk/conf/security/java.security",
];

pub(super) fn validate_member(member: &Member) -> Result<(), String> {
    let path = member.path.as_str();
    let allowed = REQUIRED.contains(&path)
        || ["jdk/lib/", "jdk/conf/", "jdk/legal/"]
            .iter()
            .any(|s| path.starts_with(s))
        || path
            .strip_prefix("jdtls/plugins/")
            .is_some_and(|s| s.ends_with(".jar") && !s.contains('/'));
    if !allowed
        || path.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "cmd" | "bat" | "sh" | "bash" | "py" | "ps1" | "exe" | "dll"
            )
        })
        || (path.ends_with(".jar") || path.ends_with(".so")) && member.size == 0
        || (path == "jdk/release" && member.size > 32768)
    {
        return Err(BAD.into());
    }
    Ok(())
}

fn digest(m: &Manifest) -> String {
    let mut members: Vec<_> = m.files.iter().collect();
    members.sort_unstable_by_key(|f| &f.path);
    let mut hash = Sha256::new();
    hash.update(format!("{} {}\n", m.version, m.arch));
    for f in members {
        hash.update(format!("{} {} {}\n", f.path, f.size, f.sha256));
    }
    format!("{:x}", hash.finalize())
}

fn plugin<'a>(m: &'a Manifest, prefix: &str) -> Result<&'a str, String> {
    let mut matches = m.files.iter().filter(|f| f.path.starts_with(prefix));
    let file = matches.next().ok_or(BAD)?;
    if matches.next().is_some() || file.size == 0 {
        return Err(BAD.into());
    }
    Ok(&file.path)
}

pub(super) fn validate_kit(m: &Manifest) -> Result<(), String> {
    if REQUIRED
        .iter()
        .any(|name| !m.files.iter().any(|f| f.path == *name && f.size > 0))
    {
        return Err("Java 包不完整，需 JDT LS、配套 JDK、许可证及来源记录".into());
    }
    plugin(m, LAUNCHER)?;
    plugin(m, OSGI)?;
    if !plugin(m, CORE)?.starts_with(&format!("{CORE}{}.", m.version)) {
        return Err("JDT LS 插件版本与清单不匹配".into());
    }
    if !digest(m).eq_ignore_ascii_case(&m.sha256) {
        return Err(DAMAGED.into());
    }
    Ok(())
}

pub(super) fn check_header(path: &str, data: &[u8], arch: &str) -> Result<(), String> {
    if path.ends_with(".jar") && !data.starts_with(b"PK\x03\x04") {
        return Err("缺少有效的 Java 插件包".into());
    }
    if path == "jdk/release" {
        let text = std::str::from_utf8(data).map_err(|_| BAD)?;
        let attr = |key: &str| {
            let mut fields = text.lines().filter_map(|line| line.strip_prefix(key));
            let value = fields.next()?.strip_prefix('"')?.strip_suffix('"')?;
            fields.next().is_none().then_some(value)
        };
        let version = attr("JAVA_VERSION=").ok_or(BAD)?;
        let mut parts = version.split('.');
        if !matches!(parts.next(), Some("21" | "25"))
            || !parts.all(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_digit()))
            || attr("OS_NAME=") != Some("Linux")
            || !attr("OS_ARCH=").is_some_and(|a| a == arch || a == "amd64" && arch == "x86_64")
        {
            return Err("需要架构匹配的 Linux JDK 21 或 25".into());
        }
    }
    Ok(())
}

pub struct JavaLauncher {
    pub jar: PathBuf,
    pub config: PathBuf,
    pub version: String,
}

// A version directory may not pick up an extra plugin or a replacement
// config. Verify the whole kit before executing it, not on each LSP query.
fn verify_files(root: &Path, m: &Manifest) -> Result<(), String> {
    let mut seen = HashSet::from([Path::new(MARKER)]);
    for member in &m.files {
        seen.extend(
            Path::new(&member.path)
                .ancestors()
                .filter(|p| !p.as_os_str().is_empty()),
        );
    }
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in dir.read_dir().map_err(|_| UNSAFE)? {
            let p = entry.map_err(|_| UNSAFE)?.path();
            let meta = p.symlink_metadata().map_err(|_| UNSAFE)?;
            if !seen.remove(p.strip_prefix(root).map_err(|_| UNSAFE)?)
                || !super::plain(&meta)
                || (!meta.is_dir() && !meta.is_file())
            {
                return Err(UNSAFE.into());
            }
            #[cfg(target_os = "linux")]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.uid() != rustix::process::geteuid().as_raw()
                    || meta.mode() & 0o7022 != 0
                    || meta.is_file() && meta.nlink() != 1
                {
                    return Err(UNSAFE.into());
                }
            }
            if meta.is_dir() {
                pending.push(p);
            }
        }
    }
    if !seen.is_empty() {
        return Err(DAMAGED.into());
    }
    for member in &m.files {
        let mut input = open_regular(&root.join(&member.path))?;
        let meta = input.metadata().map_err(|_| DAMAGED)?;
        if meta.len() != member.size {
            return Err(DAMAGED.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if m.executable(&member.path) != (meta.mode() & 0o111 != 0) {
                return Err(UNSAFE.into());
            }
        }
        member.copy_checked(&mut input, &mut io::sink(), m)?;
    }
    Ok(())
}

/// Only a verified bundle can select the direct Java invocation. An external
/// executable named jdtls remains independent of the managed layout.
pub fn java_launcher(server: &Path) -> Result<Option<JavaLauncher>, String> {
    if server.file_name().and_then(|p| p.to_str()) != Some("java") {
        return Ok(None);
    }
    let root = server.ancestors().nth(3).ok_or(UNSAFE)?;
    if server != root.join(ENTRY)
        || !root
            .parent()
            .is_some_and(|p| p.ends_with(Path::new(MANAGED).join("jdtls")))
    {
        return Err(UNSAFE.into());
    }
    ordinary_dir(root)?;
    let m = read_manifest(&root.join(MARKER))?;
    m.require("jdtls", std::env::consts::ARCH)?;
    if root.file_name() != Some(m.version.as_ref()) {
        return Err(UNSAFE.into());
    }
    verify_files(root, &m)?;
    Ok(Some(JavaLauncher {
        jar: root.join(plugin(&m, LAUNCHER)?),
        config: root.join("jdtls/config_linux"),
        version: m.version,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(path: &str) -> Member {
        Member {
            path: path.to_owned(),
            size: 64,
            sha256: "1".repeat(64),
        }
    }

    fn kit() -> Manifest {
        let mut files = REQUIRED.iter().map(|s| member(s)).collect::<Vec<_>>();
        for prefix in [LAUNCHER, CORE, OSGI] {
            files.push(member(&format!("{prefix}1.45.0.v1.jar")));
        }
        let mut m = Manifest {
            name: "jdtls".into(),
            version: "1.45.0".into(),
            arch: "x86_64".into(),
            entry: ENTRY.into(),
            sha256: String::new(),
            files,
        };
        m.sha256 = digest(&m);
        m
    }

    #[test]
    fn java_consent_covers_both_tools_and_all_plugins() {
        let mut m = kit();
        assert!(m.require("jdtls", "x86_64").is_ok());
        assert!(m.require("jdtls", "aarch64").is_err());
        assert!(m.executable(ENTRY));
        assert!(m.executable("jdk/bin/javac"));
        assert!(m.executable("jdk/lib/jspawnhelper"));
        assert!(!m.executable(CONFIG));
        m.files.reverse();
        assert!(m.validate().is_ok());
        m.files[0].sha256 = "2".repeat(64);
        assert_eq!(m.validate().unwrap_err(), DAMAGED);
        for required in REQUIRED {
            let mut m = kit();
            m.files.retain(|f| f.path != *required);
            m.sha256 = digest(&m);
            assert!(m.validate().is_err(), "missing {required}");
        }
        for extra in [
            "jdk/bin/unknown",
            "jdk/lib/bootstrap.sh",
            "jdtls/plugins/nested/more.jar",
            "jdtls/plugins/org.eclipse.equinox.launcher_1.2.3.jar",
        ] {
            let mut m = kit();
            m.files.push(member(extra));
            m.sha256 = digest(&m);
            assert!(m.validate().is_err(), "unexpected {extra}");
        }
        let mut m = kit();
        m.version = "1.2.3".into();
        m.sha256 = digest(&m);
        assert!(m.validate().is_err());
    }

    #[test]
    fn require_matching_jdk_platform_and_plugin_signature() {
        let release = |v: &str, os: &str, cpu: &str| {
            check_header(
                "jdk/release",
                format!("JAVA_VERSION=\"{v}\"\nOS_NAME=\"{os}\"\nOS_ARCH=\"{cpu}\"\n").as_bytes(),
                "x86_64",
            )
        };
        assert!(release("21.0.13.1", "Linux", "amd64").is_ok());
        assert!(release("25", "Linux", "x86_64").is_ok());
        assert!(release("17", "Linux", "amd64").is_err());
        assert!(release("21", "Linux", "aarch64").is_err());
        assert!(release("21", "Darwin", "x86_64").is_err());
        assert!(check_header("lib.jar", b"PK\x03\x04", "x86_64").is_ok());
        assert!(check_header("lib.jar", b"#! /bin/sh", "x86_64").is_err());
        assert!(java_launcher(Path::new("/usr/bin/java")).is_err());
        assert!(
            java_launcher(Path::new("/usr/bin/jdtls"))
                .unwrap()
                .is_none()
        );
    }
}
