//! The login directory, tools, stage and version all stay pinned by fd.
//! No command interpreter or external archiver participates in publication.
use super::{Fault, MAGIC, Reply, Request, classify, encode, target};
use forge_remote::bundle::{MANAGED, MARKER, MAX_MANIFEST, Manifest};
use forge_tools::transport::{read_frame, write_frame};
use rustix::fs::{self, FlockOperation, Mode, OFlags, RenameFlags, ResolveFlags};
use std::{
    collections::HashSet,
    fs::{File, Permissions},
    io::{self, Read, Write},
    os::unix::{
        fs::{MetadataExt, PermissionsExt},
        io::AsRawFd,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Fault>;
const ARCH: &str = std::env::consts::ARCH;
const DIR: Mode = Mode::RWXU;
const FILE: Mode = Mode::RUSR.union(Mode::WUSR);

fn uid() -> u32 {
    rustix::process::geteuid().as_raw()
}
fn owned(file: &File, dir: bool) -> Result<()> {
    let m = file.metadata().map_err(|_| Fault::Restricted)?;
    if m.uid() != uid()
        || m.mode() & 0o7022 != 0
        || (if dir {
            !m.is_dir()
        } else {
            !m.is_file() || m.nlink() != 1
        })
    {
        return Err(Fault::Restricted);
    }
    Ok(())
}
fn user_prefix(file: &File) -> Result<()> {
    let m = file.metadata().map_err(|_| Fault::Restricted)?;
    if m.uid() != uid() || m.mode() & 0o4002 != 0 || !m.is_dir() {
        return Err(Fault::Restricted);
    }
    Ok(())
}
fn open_raw(dir: &File, name: &str, flags: OFlags, mode: Mode) -> Result<File> {
    Ok(File::from(
        fs::openat2(
            dir,
            name,
            flags | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::NOCTTY,
            mode,
            ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
        )
        .map_err(|_| Fault::Restricted)?,
    ))
}
fn open(dir: &File, name: &str, flags: OFlags, mode: Mode) -> Result<File> {
    let file = open_raw(dir, name, flags, mode)?;
    owned(&file, flags.contains(OFlags::DIRECTORY))?;
    Ok(file)
}
fn read(dir: &File, path: &str) -> Result<File> {
    open(dir, path, OFlags::RDONLY, Mode::empty())
}
fn create(dir: &File, path: &str) -> Result<File> {
    open(
        dir,
        path,
        OFlags::CREATE | OFlags::EXCL | OFlags::WRONLY,
        FILE,
    )
}
fn open_dir(dir: &File, part: &str, make: bool, prefix: bool) -> Result<File> {
    let mut created = false;
    if make {
        match fs::mkdirat(dir, part, DIR) {
            Ok(()) => created = true,
            Err(rustix::io::Errno::EXIST) => {}
            Err(_) => return Err(Fault::Disk),
        }
    }
    let file = open_raw(dir, part, OFlags::DIRECTORY | OFlags::RDONLY, Mode::empty())?;
    if prefix {
        user_prefix(&file)?;
    } else {
        // A newly created strict directory inside a setgid prefix (e.g.
        // ~/.local/share) inherits S_ISGID from the kernel; strip it before
        // enforcing the strict mode check.
        if created
            && file
                .metadata()
                .is_ok_and(|m| m.uid() == uid() && m.is_dir() && m.mode() & 0o7777 == 0o2700)
        {
            fs::fchmod(&file, DIR).map_err(|_| Fault::Disk)?;
        }
        owned(&file, true)?;
    }
    Ok(file)
}
fn folder(dir: &File, part: &str, make: bool) -> Result<File> {
    open_dir(dir, part, make, false)
}
fn anchor(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}
fn identity(file: &File) -> Result<(u64, u64)> {
    let m = file.metadata().map_err(|_| Fault::Changed)?;
    Ok((m.dev(), m.ino()))
}
fn publish(from: &File, src: &str, to: &File, dest: &str) -> Result<()> {
    fs::renameat_with(from, src, to, dest, RenameFlags::NOREPLACE).map_err(|e| {
        if e == rustix::io::Errno::EXIST {
            Fault::Conflict
        } else {
            Fault::Disk
        }
    })
}

fn request() -> Result<Request> {
    let data = read_frame(&mut io::stdin().lock()).map_err(|_| Fault::Changed)?;
    let json = data
        .strip_prefix(MAGIC)
        .filter(|s| s.len() <= MAX_MANIFEST + 1024)
        .ok_or(Fault::Restricted)?;
    serde_json::from_slice(json).map_err(|_| Fault::Restricted)
}

pub(super) fn dispatch() -> Result<Reply> {
    if uid() == 0 || uid() != rustix::process::getuid().as_raw() {
        return Err(Fault::Restricted);
    }
    if !matches!(ARCH, "x86_64" | "aarch64") {
        return Err(Fault::Unsupported);
    }
    let home = std::env::current_dir().map_err(|_| Fault::Restricted)?;
    if !home.is_absolute()
        || home.parent().is_none()
        || std::env::var_os("HOME").as_deref() != Some(home.as_os_str())
    {
        return Err(Fault::Restricted);
    }
    let req = request()?;
    let mut tools = File::open(".").map_err(|_| Fault::Restricted)?;
    user_prefix(&tools)?;
    let (name, make) = match &req {
        Request::ProbeAccount { login } if Some(login.as_str()) == home.to_str() => {
            super::check_login(login).map_err(|_| Fault::Restricted)?;
            // No lock or mkdir: even a first probe is a read-only operation.
            let report = forge_remote::toolchain::probe_account(&home);
            if !super::valid_account_report(login, &report) {
                return Err(Fault::Changed);
            }
            return Ok(Reply::Account(Box::new(report)));
        }
        Request::Stage { login, manifest: m } if Some(login.as_str()) == home.to_str() => {
            m.require(&m.name, ARCH).map_err(|_| Fault::Arch)?;
            (m.name.as_str(), true)
        }
        Request::Remove {
            login,
            tool,
            version,
        } if Some(login.as_str()) == home.to_str() && target(tool, version) => {
            (tool.as_str(), false)
        }
        _ => return Err(Fault::Restricted),
    };
    for (i, part) in MANAGED.split('/').enumerate() {
        let prefix = matches!((i, part), (0, ".local") | (1, "share"));
        tools = open_dir(&tools, part, make, prefix)?;
    }
    fs::flock(&tools, FlockOperation::NonBlockingLockExclusive).map_err(|_| Fault::Busy)?;
    let parent = folder(&tools, name, make)?;
    match req {
        Request::Stage { manifest: m, .. } => stage(&home, &tools, &parent, &m),
        Request::Remove { tool, version, .. } => remove(&tools, &parent, &tool, &version),
        _ => Err(Fault::Restricted),
    }?;
    Ok(Reply::Complete)
}

fn scratch(dir: &File) -> Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(".staging-")
        .rand_bytes(24)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(anchor(dir))
        .map_err(|_| Fault::Disk)
}
fn stage(home: &Path, tools: &File, parent: &File, m: &Manifest) -> Result<()> {
    if fs::statat(parent, m.version.as_str(), fs::AtFlags::SYMLINK_NOFOLLOW).is_ok() {
        return Err(Fault::Conflict);
    }
    let tmp = scratch(tools)?;
    let name = tmp
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Fault::Disk)?;
    let token = name.strip_prefix(".staging-").ok_or(Fault::Disk)?;
    let stage = folder(tools, name, false)?;
    let reply = Reply::Ready {
        home: home.to_str().ok_or(Fault::Restricted)?.into(),
        token: token.into(),
    };
    write_frame(
        &mut io::stdout().lock(),
        &encode(&reply).map_err(|_| Fault::Disk)?,
    )
    .map_err(|_| Fault::Changed)?;
    // EOF, a timeout or a non-matching token drops our TempDir, including
    // incomplete SFTP data. A lost connection can never promote a partial file.
    let (tx, rx) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("bundle-ack".into())
        .spawn(move || {
            let _ = tx.send(request());
        })
        .map_err(|_| Fault::Disk)?;
    let ack = rx
        .recv_timeout(Duration::from_secs(930))
        .map_err(|_| Fault::Changed)??;
    if !matches!(ack, Request::Publish(value) if value==token) {
        return Err(Fault::Changed);
    }
    install_payload(&stage, parent, m, test_version)?;
    tmp.close().map_err(|_| Fault::Uncertain)
}

fn install_payload(
    stage: &File,
    parent: &File,
    m: &Manifest,
    verify: fn(&File, &Manifest) -> Result<()>,
) -> Result<()> {
    let mut input = read(stage, "payload")?;
    let total = m.require(&m.name, ARCH).map_err(|_| Fault::Arch)?;
    let meta = input.metadata().map_err(|_| Fault::Disk)?;
    if meta.len() != total || meta.mode() & 0o077 != 0 {
        return Err(Fault::BadHash);
    }
    let tree = folder(stage, "tree", true)?;
    for member in &m.files {
        let mut dir = tree.try_clone().map_err(|_| Fault::Disk)?;
        let mut parts = member.path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                let mut out = create(&dir, part)?;
                member
                    .copy_checked(&mut input, &mut out, m)
                    .map_err(|_| Fault::BadHash)?;
                if m.executable(&member.path) {
                    fs::fchmod(&out, DIR).map_err(|_| Fault::Disk)?;
                }
                out.sync_all().map_err(|_| Fault::Disk)?;
            } else {
                dir = folder(&dir, part, true)?;
            }
        }
    }
    if input.read(&mut [0]).map_err(|_| Fault::Disk)? != 0 {
        return Err(Fault::BadHash);
    }
    let id = identity(&tree)?;
    publish(stage, "tree", parent, &m.version)?;
    let result = (|| {
        if identity(&folder(parent, &m.version, false)?)? != id {
            return Err(Fault::Changed);
        }
        verify(&tree, m)?;
        // Only a verified tool has a discovery / uninstall receipt.
        let mut marker = create(&tree, MARKER)?;
        let raw = serde_json::to_vec(m).map_err(|_| Fault::Disk)?;
        marker
            .write_all(&raw)
            .and_then(|_| marker.sync_all())
            .map_err(|_| Fault::Disk)?;
        tree.sync_all().map_err(|_| Fault::Disk)?;
        parent.sync_all().map_err(|_| Fault::Disk)
    })();
    if let Err(reason) = result {
        if folder(parent, &m.version, false)
            .and_then(|f| identity(&f))
            .ok()
            != Some(id)
            || publish(parent, &m.version, stage, "tree").is_err()
        {
            return Err(Fault::Uncertain);
        }
        return Err(reason);
    }
    Ok(())
}

fn test_version(tree: &File, m: &Manifest) -> Result<()> {
    let bin = read(tree, &m.entry)?;
    if bin.metadata().map_err(|_| Fault::Disk)?.mode() & 0o777 != 0o700 {
        return Err(Fault::Restricted);
    }
    // The kernel resolves /proc/self/fd before closing CLOEXEC descriptors.
    let mut command = Command::new(anchor(&bin));
    if m.name == "ctags" {
        command.arg("--options=NONE");
    }
    // A Java kit carries two versions. The core plugin filename was checked
    // against the JDT LS version; compare this executable to its JDK release.
    let java = m.name == "jdtls";
    let release = if java {
        let mut data = String::new();
        read(tree, "jdk/release")?
            .take(32769)
            .read_to_string(&mut data)
            .map_err(|_| Fault::Version)?;
        let v = data
            .lines()
            .find_map(|s| {
                s.strip_prefix("JAVA_VERSION=\"")
                    .and_then(|s| s.strip_suffix('"'))
            })
            .ok_or(Fault::Version)?;
        Some(v.to_owned())
    } else {
        None
    };
    let mut child = forge_tools::process::ChildGuard::new(
        command
            .arg(if java { "-version" } else { "--version" })
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                if e.raw_os_error() == Some(8) {
                    Fault::Arch
                } else {
                    Fault::Version
                }
            })?,
    );
    // Bound each output stream. A full pipe cannot stall the parent.
    let deadline = Instant::now() + Duration::from_secs(8);
    let (tx, rx) = mpsc::sync_channel(2);
    let streams: [Box<dyn Read + Send>; 2] = [
        Box::new(child.take_stdout().ok_or(Fault::Version)?),
        Box::new(child.take_stderr().ok_or(Fault::Version)?),
    ];
    for stream in streams {
        let tx = tx.clone();
        if thread::Builder::new()
            .spawn(move || {
                let mut buf = vec![];
                let _ = stream.take(16384).read_to_end(&mut buf);
                let _ = tx.send(buf);
            })
            .is_err()
        {
            return Err(Fault::Version);
        }
    }
    drop(tx);
    let ok = child
        .wait_until(deadline)
        .map_err(|_| Fault::Timeout)?
        .success();
    let mut output = String::new();
    for _ in 0..2 {
        let bytes = rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|_| Fault::Timeout)?;
        output.push_str(&String::from_utf8_lossy(&bytes));
        output.push('\n');
    }
    classify(&m.name, release.as_ref().unwrap_or(&m.version), ok, &output)
}

fn remove(tools: &File, parent: &File, name: &str, version: &str) -> Result<()> {
    if !target(name, version) {
        return Err(Fault::Restricted);
    }
    let dir = folder(parent, version, false)?;
    let mut bytes = Vec::new();
    read(&dir, MARKER)?
        .take(MAX_MANIFEST as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Fault::Changed)?;
    let m = Manifest::parse(&bytes).map_err(|_| Fault::Changed)?;
    if m.version != version || m.require(name, ARCH).is_err() {
        return Err(Fault::Changed);
    }
    let mut paths = HashSet::from([MARKER.to_owned()]);
    for item in &m.files {
        let mut src = read(&dir, &item.path)?;
        if src.metadata().map_err(|_| Fault::Disk)?.len() != item.size {
            return Err(Fault::Changed);
        }
        item.copy_checked(&mut src, &mut io::sink(), &m)
            .map_err(|_| Fault::Changed)?;
        for path in Path::new(&item.path)
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
        {
            paths.insert(path.to_str().ok_or(Fault::Changed)?.into());
        }
    }
    // Never delete a user-added file or an unknown subtree.
    check_exact(&dir, "", &mut paths)?;
    if !paths.is_empty() {
        return Err(Fault::Changed);
    }
    let tmp = scratch(tools)?;
    let quarantine = folder(
        tools,
        tmp.path()
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(Fault::Disk)?,
        false,
    )?;
    let id = identity(&dir)?;
    publish(parent, version, &quarantine, "removed")?;
    if folder(&quarantine, "removed", false)
        .and_then(|f| identity(&f))
        .ok()
        != Some(id)
    {
        let _ = tmp.keep();
        return Err(Fault::Uncertain);
    }
    tmp.close().map_err(|_| Fault::Uncertain)
}
fn check_exact(dir: &File, prefix: &str, paths: &mut HashSet<String>) -> Result<()> {
    for item in std::fs::read_dir(anchor(dir)).map_err(|_| Fault::Disk)? {
        let item = item.map_err(|_| Fault::Disk)?;
        let leaf = item.file_name().into_string().map_err(|_| Fault::Changed)?;
        let path = format!("{prefix}{leaf}");
        if !paths.remove(&path) {
            return Err(Fault::Changed);
        }
        let ty = item.file_type().map_err(|_| Fault::Changed)?;
        if ty.is_dir() {
            check_exact(&folder(dir, &leaf, false)?, &format!("{path}/"), paths)?;
        } else if !ty.is_file() {
            return Err(Fault::Changed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
