//! The explicitly authorized project-index RPC owns one of these pools.
//! The legacy single-snapshot --intel-stdio endpoint never shares it.
mod launch;
mod target;

use super::{CANCELLED, INVALID, clang, line, valid_snapshot};
use crate::index::{ErrorCode, IndexError, Navigation, RenamePlan};
use crate::tags::Symbol;
use forge_tools::lsp::{LspClient, Position, SymbolRequest};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};
use url::Url;

const IDLE: Duration = Duration::from_secs(930);
const MAX_COMMANDS: usize = 32;
pub(crate) enum Outcome {
    Hits(Vec<Symbol>, bool),
    Rename(RenamePlan),
}
const DB_GUIDE: &str = "缺少可用的 compile_commands.json：请放在项目根或当前文件所属子工程根目录（如 kernel-5.10）；内核运行 ./scripts/clang-tools/gen_compile_commands.py，AOSP 设置 SOONG_GEN_COMPDB=1 后生成编译库";
const JAVA_GUIDE: &str = "jdtls 需要 pom.xml、build.gradle 或 .classpath，只有 Android.bp 的 AOSP 模块请生成 .classpath 或使用 ctags";

/// Desktop-side availability check only: never launches a server.
pub(crate) fn has_database(root: &Path, relative: &str) -> bool {
    let Some(file) = target::checked(root, relative) else {
        return false;
    };
    clang::database::path(root, &file).is_some()
}

/// Explain why no usable `compile_commands.json` was found for `relative`.
pub(crate) fn diagnose_database(root: &Path, relative: &str) -> String {
    match target::checked(root, relative) {
        Some(file) => clang::database::diagnose(root, &file),
        None => DB_GUIDE.to_owned(),
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum ProjectMeta {
    File(PathBuf, SystemTime, u64),
    Synthetic(PathBuf),
}

#[derive(PartialEq)]
struct Key {
    root: PathBuf,
    server: PathBuf,
    java_home: Option<PathBuf>,
    executable: (SystemTime, u64),
    metadata: ProjectMeta,
}

fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = path.metadata().ok()?;
    if !m.is_file() {
        return None;
    }
    Some((m.modified().ok()?, m.len()))
}

impl Key {
    fn checked(
        root: &Path,
        server: &Path,
        java_home: Option<&Path>,
        database: Option<&Path>,
        scope: Option<&Path>,
    ) -> Result<Self, IndexError> {
        // The caller resolves trusted executables, including an explicitly
        // approved AOSP prebuilt. Never discover or execute a project command.
        if !clang::absolute(server)
            || !clang::absolute(root)
            || root.parent().is_none()
            || clang::canonical(root).as_deref() != Some(root)
        {
            return Err(INVALID.into());
        }
        let executable = stamp(server).ok_or("语言服务程序不可用")?;
        if clang::canonical(server).as_deref() != Some(server) {
            return Err("语言服务程序路径已变更，请重新探测".into());
        }
        let (markers, missing): (&[&'static str], _) = if let Some(home) = java_home {
            if !clang::absolute(home)
                || home.starts_with(root)
                || server.starts_with(root)
                || clang::canonical(home).as_deref() != Some(home)
                || !home
                    .join("bin")
                    .join(if cfg!(windows) { "java.exe" } else { "java" })
                    .is_file()
            {
                return Err("jdtls 未找到可用的 JAVA_HOME/bin/java".into());
            }
            (&["pom.xml", "build.gradle", ".classpath"], JAVA_GUIDE)
        } else {
            if let Some(authorized) = std::env::var_os("FORGETERM_CLANGD_ROOT") {
                let path = Path::new(&authorized);
                if !clang::absolute(path)
                    || !root.starts_with(path)
                    || clang::canonical(path).as_deref() != Some(path)
                {
                    return Err("工程不在代理指定的 FORGETERM_CLANGD_ROOT 内".into());
                }
            }
            (&["compile_commands.json"], DB_GUIDE)
        };
        let metadata = if java_home.is_none() {
            if let Some(path) = database {
                if !path.starts_with(root)
                    || clang::canonical(path).as_deref() != Some(path)
                    || !path.symlink_metadata().is_ok_and(|m| m.is_file())
                {
                    return Err(IndexError::new(ErrorCode::DatabaseInvalid, DB_GUIDE));
                }
                let (time, size) = stamp(path)
                    .ok_or_else(|| IndexError::new(ErrorCode::DatabaseInvalid, DB_GUIDE))?;
                ProjectMeta::File(path.to_owned(), time, size)
            } else {
                let synthetic_scope = scope
                    .filter(|dir| {
                        dir.starts_with(root) && clang::canonical(dir).as_deref() == Some(*dir)
                    })
                    .map(Path::to_path_buf)
                    .unwrap_or_else(|| root.to_path_buf());
                ProjectMeta::Synthetic(synthetic_scope)
            }
        } else {
            markers
                .iter()
                .find_map(|&name| {
                    let path = root.join(name);
                    if !path.symlink_metadata().ok()?.is_file() {
                        return None;
                    }
                    let (time, size) = stamp(&path)?;
                    Some(ProjectMeta::File(path, time, size))
                })
                .ok_or(missing)?
        };
        Ok(Self {
            root: root.into(),
            server: server.into(),
            java_home: java_home.map(Path::to_owned),
            executable,
            metadata,
        })
    }

    fn error(&self, e: io::Error) -> String {
        let service = if self.java_home.is_some() {
            "jdtls"
        } else {
            "clangd"
        };
        let problem = match e.kind() {
            io::ErrorKind::Interrupted => return CANCELLED.to_owned(),
            io::ErrorKind::TimedOut => "响应超时",
            io::ErrorKind::PermissionDenied => "权限不足",
            _ => "启动或响应异常，请检查版本和运行条件",
        };
        format!("{service} {problem}")
    }
}

struct Session {
    // Field drop order matters: kill the owned process group before cleanup.
    client: LspClient,
    _scratch: tempfile::TempDir,
    key: Key,
    scope: Option<PathBuf>,
    commands: HashMap<PathBuf, bool>,
    last: Instant,
}

/// At most one clangd and one jdtls per authorized workspace connection.
#[derive(Default)]
pub struct Pool {
    slots: [Option<Session>; 2],
}

impl Pool {
    pub fn reap_idle(&mut self) {
        for slot in &mut self.slots {
            if slot.as_ref().is_some_and(|s| s.last.elapsed() >= IDLE) {
                *slot = None;
            }
        }
    }

    /// Accept a snapshot and 0-based scalar coordinates. The connection has
    /// already authenticated the physical project root and tool selection.
    #[allow(clippy::too_many_arguments)]
    pub fn definition(
        &mut self,
        root: &Path,
        relative: &str,
        server: &Path,
        java_home: Option<&Path>,
        text: &str,
        row: usize,
        col: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<Vec<Symbol>, String> {
        match self
            .navigate(
                root, relative, server, java_home, text, row, col, None, cancelled,
            )
            .map_err(|e| e.message)?
        {
            Outcome::Hits(hits, _) => Ok(hits),
            Outcome::Rename(_) => Err(INVALID.into()),
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn navigate(
        &mut self,
        root: &Path,
        relative: &str,
        server: &Path,
        java_home: Option<&Path>,
        text: &str,
        row: usize,
        col: usize,
        operation: Option<&Navigation>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Outcome, IndexError> {
        self.reap_idle();
        if cancelled() {
            return Err(CANCELLED.into());
        }
        let started = Instant::now();
        let stop = || cancelled() || started.elapsed() >= Duration::from_secs(34);
        let language = match (
            relative
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_lowercase())
                .as_deref(),
            java_home.is_some(),
        ) {
            (Some("c" | "h"), false) => "c",
            (Some("cc" | "cpp" | "hpp" | "cxx" | "hh" | "hxx"), false) => "cpp",
            (Some("java"), true) => "java",
            (Some("kt" | "kts"), true) => "kotlin",
            _ => return Err(INVALID.into()),
        };
        if !valid_snapshot(text, row, col) || forge_project::binary_or_private(text.as_bytes()) {
            return Err(INVALID.into());
        }
        let source = line(text, row).ok_or(INVALID)?;
        let position = Position {
            line: row as u32,
            character: source.chars().take(col).map(char::len_utf16).sum::<usize>() as u32,
        };
        let name = target::identifier(source, col);
        if self
            .slots
            .iter()
            .flatten()
            .any(|session| session.key.root != root)
        {
            self.slots = Default::default();
        }
        let slot = &mut self.slots[usize::from(java_home.is_some())];
        let file = target::checked(root, relative).ok_or(INVALID)?;
        let (database, synthetic_scope) = if java_home.is_none() {
            let db = clang::database::path(root, &file);
            let scope = if db.is_none() {
                clang::database::module_scope(root, &file)
            } else {
                None
            };
            (db, scope)
        } else {
            (None, None)
        };
        let key = Key::checked(
            root,
            server,
            java_home,
            database.as_deref(),
            synthetic_scope.as_deref(),
        )
        .inspect_err(|_| *slot = None)?;
        let uri = Url::from_file_path(&file).map_err(|_| INVALID)?;
        if slot.as_ref().is_some_and(|s| {
            s.key != key
                || s.scope.as_deref().is_some_and(|dir| !file.starts_with(dir))
                || (s.commands.len() >= MAX_COMMANDS && !s.commands.contains_key(&file))
        }) {
            *slot = None;
        }
        let map_clang_err = |e: super::Failure| -> IndexError {
            if stop() {
                IndexError::from(CANCELLED)
            } else {
                match e {
                    super::Failure::Database => IndexError::new(
                        ErrorCode::DatabaseInvalid,
                        clang::database::diagnose(root, &file),
                    ),
                    super::Failure::NoEntry => IndexError::new(
                        ErrorCode::CompileEntryMissing,
                        clang::diagnostic(e).message,
                    ),
                    _ => clang::diagnostic(e).message.into(),
                }
            }
        };
        let (arguments, synthetic) = if java_home.is_some() {
            (None, false)
        } else if let Some(&cached_synthetic) = slot.as_ref().and_then(|s| s.commands.get(&file)) {
            (None, cached_synthetic)
        } else {
            let (args, synth) = match &key.metadata {
                ProjectMeta::File(..) => {
                    match clang::database::arguments(root, &file, language, &stop) {
                        Ok(args) => (args, false),
                        Err(super::Failure::NoEntry) if !stop() => (
                            clang::database::synthesize_arguments(root, &file, language)
                                .map_err(&map_clang_err)?,
                            true,
                        ),
                        Err(e) => return Err(map_clang_err(e)),
                    }
                }
                ProjectMeta::Synthetic(_) => (
                    clang::database::synthesize_arguments(root, &file, language)
                        .map_err(&map_clang_err)?,
                    true,
                ),
            };
            (Some(args), synth)
        };
        if stop() {
            return Err(CANCELLED.into());
        }

        // Take ownership before any I/O; a failed or cancelled transaction
        // cannot leave a late reply queued for a subsequent document.
        let mut session = match slot.take() {
            Some(existing) => {
                if let Some(args) = &arguments {
                    existing
                        .client
                        .clang_command(
                            file.to_str().ok_or(INVALID)?,
                            root.to_str().ok_or(INVALID)?,
                            args,
                        )
                        .map_err(|e| key.error(e))?;
                }
                existing
            }
            None => launch::start(key, &file, arguments.as_deref(), &stop)?,
        };
        if arguments.is_some() {
            session.commands.insert(file, synthetic);
        }
        let client = &mut session.client;
        client
            .did_open(uri.as_str(), language, text)
            .map_err(|e| session.key.error(e))?;
        let timeout = if synthetic {
            Duration::from_secs(6)
        } else {
            Duration::from_secs(20)
        };
        let op = match operation {
            Some(Navigation::Declaration) => Some(SymbolRequest::Declaration),
            Some(Navigation::References) => Some(SymbolRequest::References),
            Some(Navigation::Rename(new)) => Some(SymbolRequest::Rename(new)),
            _ => None,
        };
        let reply = match op {
            None => client.definition_while(uri.as_str(), position, timeout, &stop),
            Some(op) => client.symbol_while(uri.as_str(), position, op, timeout, &stop),
        }
        .map_err(|e| {
            if let Some(op) = operation
                && e.kind() == io::ErrorKind::Unsupported
            {
                format!("当前语言服务未提供{}，请检查服务版本和项目配置", op.label())
            } else {
                session.key.error(e)
            }
        })?;
        client
            .did_close(uri.as_str())
            .map_err(|e| session.key.error(e))?;
        let result = if let Some(Navigation::Rename(new)) = operation {
            let plan = target::rename(&reply, uri.as_str(), text, &name, new)?;
            if !plan.valid_for(text, row, col) {
                return Err("重命名包含不匹配或非标识符修改，已拒绝".into());
            }
            Outcome::Rename(plan)
        } else {
            let mut hits = target::locations(&reply, root, relative, text, &name, &stop)?;
            if matches!(
                operation,
                Some(Navigation::Preview | Navigation::References)
            ) {
                target::snippets(&mut hits, root, relative, text, &stop)?;
            }
            Outcome::Hits(hits, synthetic)
        };
        session.last = Instant::now();
        *slot = Some(session);
        Ok(result)
    }
}
