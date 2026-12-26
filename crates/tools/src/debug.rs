//! Blocking local debugger for one authorized program and one source file.
//! A worker owns the session, including shutdown. Never call it on the UI thread.
use crate::{
    DapClient, Message,
    transport::ToolProcess,
    workspace::{local, ordinary},
};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const CONTROL: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(50);
const STOP: Duration = Duration::from_secs(2);
const MAX_FRAMES: usize = 24;
const MAX_VARIABLES: usize = 64;
const CANCELLED: &str = "已取消调试";
pub const MAX_BREAKPOINTS: usize = 64;

#[derive(Clone, Debug)]
pub struct Launch {
    pub adapter: PathBuf,
    pub program: PathBuf,
    pub source: PathBuf,
    /// Strictly increasing one-based lines in the saved source file.
    pub lines: Vec<u32>,
}

#[derive(Debug)]
pub struct Pause {
    pub reason: String,
    /// A display hint only. Never open a path supplied by the adapter.
    pub source: Option<PathBuf>,
    /// One-based. A frame without line information has line zero.
    pub line: u32,
    pub frames: Vec<String>,
    pub variables: Vec<String>,
}

#[derive(Debug)]
pub enum Outcome {
    Paused(Pause),
    Exited,
}

fn regular(path: &Path) -> bool {
    if !local(path) || path.as_os_str().len() > 4096 {
        return false;
    }
    let path = ordinary(path);
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let Ok(meta) = part.symlink_metadata() else {
            return false;
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return false;
            }
        }
        if part == path {
            return meta.is_file();
        }
        if !meta.is_dir() {
            return false;
        }
    }
    false
}

// Executable selection is explicit. Reject shell wrappers even where the OS
// would accept a shebang. This format check does not establish trust.
fn native(path: &Path) -> bool {
    if !regular(path) {
        return false;
    }
    #[cfg(windows)]
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if !path
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
        {
            return false;
        }
    }
    let mut magic = [0; 4];
    if File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_err()
    {
        return false;
    }
    #[cfg(windows)]
    return magic.starts_with(b"MZ");
    #[cfg(target_os = "macos")]
    return matches!(
        u32::from_be_bytes(magic),
        0xcafebabe | 0xcafebabf | 0xcffaedfe | 0xfeedfacf
    );
    #[cfg(not(any(windows, target_os = "macos")))]
    return &magic == b"\x7fELF";
}

impl Launch {
    pub fn validate(&self) -> Result<(), String> {
        if self.lines.is_empty()
            || self.lines.len() > MAX_BREAKPOINTS
            || self
                .lines
                .iter()
                .any(|&line| line == 0 || line > i32::MAX as u32)
            || self.lines.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(format!(
                "请提供 1 至 {MAX_BREAKPOINTS} 个按升序排列且不重复的有效断点行号"
            ));
        }
        if !regular(&self.source) {
            return Err("断点源文件须为本机普通文件的绝对路径".into());
        }
        if !native(&self.adapter) {
            return Err("请指定本机可信 lldb-dap 可执行文件的绝对路径".into());
        }
        if !native(&self.program) {
            return Err("请选择本机原生可执行程序，不支持脚本或快捷方式".into());
        }
        Ok(())
    }

    fn spawn(&self) -> Result<DapClient, String> {
        let adapter = ordinary(&self.adapter);
        let mut command = Command::new(adapter);
        command
            .args(["--repl-mode", "variable"])
            .current_dir(adapter.parent().ok_or("调试器路径无效")?)
            .env_clear();
        for key in ["SystemRoot", "WINDIR", "TMP", "TEMP", "TMPDIR"] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        ToolProcess::spawn_project(&mut command)
            .map(DapClient::from_tool)
            .map_err(|e| format!("启动调试器失败 ({e})"))
    }
}

pub struct Session {
    client: Option<DapClient>,
    cancel: Arc<AtomicBool>,
    thread: i64,
}

impl Session {
    pub fn start(launch: Launch) -> Result<(Self, Outcome), String> {
        Self::start_cancellable(launch, Arc::new(AtomicBool::new(false)))
    }

    pub fn start_cancellable(
        launch: Launch,
        cancel: Arc<AtomicBool>,
    ) -> Result<(Self, Outcome), String> {
        if cancel.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        launch.validate()?;
        let mut session = Self {
            client: Some(launch.spawn()?),
            cancel,
            thread: 0,
        };
        let outcome = session.drive(Action::Start(&launch))?;
        Ok((session, outcome))
    }

    /// Resume the stopped thread. The adapter response has a deadline, but
    /// the program itself has no runtime limit. Signal the shared flag to stop.
    pub fn resume(&mut self, step: bool) -> Result<Outcome, String> {
        self.drive(Action::Resume(step))
    }

    fn drive(&mut self, action: Action<'_>) -> Result<Outcome, String> {
        let mut client = self.client.take().ok_or("调试会话已结束")?;
        let mut driver = Driver {
            client: &mut client,
            cancel: &self.cancel,
            ended: false,
            initialized: false,
            stopped: None,
        };
        match driver.run(action, &mut self.thread) {
            Ok(Outcome::Paused(snapshot)) => {
                self.client = Some(client);
                Ok(Outcome::Paused(snapshot))
            }
            Ok(Outcome::Exited) => Ok(Outcome::Exited),
            Err(error) => {
                let _ = client.stop(STOP);
                Err(error)
            }
        }
    }

    pub fn stop(mut self) -> Result<(), String> {
        if let Some(client) = self.client.take() {
            client.stop(STOP).map_err(transport_error)?;
        }
        Ok(())
    }
}

enum Action<'a> {
    Start(&'a Launch),
    Resume(bool),
}

struct Driver<'a> {
    client: &'a mut DapClient,
    cancel: &'a AtomicBool,
    ended: bool,
    initialized: bool,
    stopped: Option<Value>,
}

fn transport_error(error: io::Error) -> String {
    format!("调试协议通信失败 ({})", error.kind())
}

fn display(value: &Value) -> String {
    let mut text = String::new();
    for (i, c) in value.as_str().unwrap_or_default().chars().enumerate() {
        if i == 240 {
            text.push('…');
            break;
        }
        if c.is_control()
            || matches!(c,'\u{061c}'|'\u{200e}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        {
            text.push(' ');
        } else {
            text.push(c);
        }
    }
    text
}

// DAP replies in request order. Never continue with a partial set or let
// a silently relocated breakpoint disagree with the editor gutter.
fn verify_breakpoints(lines: &[u32], body: &Value) -> Result<(), String> {
    let replies = body["breakpoints"]
        .as_array()
        .filter(|items| items.len() == lines.len())
        .ok_or("调试器确认的断点数量不符")?;
    for (&line, point) in lines.iter().zip(replies) {
        if point["verified"] != true {
            return Err(format!(
                "第 {line} 行断点未解析，请检查调试符号、可执行行及 LLDB 配套组件（如 lldb-server）"
            ));
        }
        if let Some(actual) = point.get("line")
            && actual.as_u64() != Some(u64::from(line))
        {
            return Err(format!("调试器未精确定位第 {line} 行，请改选可执行行"));
        }
    }
    Ok(())
}

impl Driver<'_> {
    fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(CANCELLED.into());
        }
        Ok(())
    }

    // Events may precede the corresponding reply. In particular a very short
    // step can stop again before the adapter acknowledges "next".
    fn receive(&mut self, deadline: Option<Instant>) -> Result<Option<(String, Value)>, String> {
        self.check()?;
        let timeout = if let Some(end) = deadline {
            end.checked_duration_since(Instant::now())
                .ok_or("调试器响应超时")?
                .min(POLL)
        } else {
            POLL
        };
        match self.client.recv(timeout) {
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {}
            Err(e) => return Err(transport_error(e)),
            Ok(Message::Event { event, body }) => match event.as_str() {
                "initialized" => self.initialized = true,
                "exited" | "terminated" => self.ended = true,
                "stopped" if self.stopped.is_none() => self.stopped = Some(body),
                _ => {}
            },
            Ok(Message::Response {
                command,
                success: true,
                body,
                ..
            }) => return Ok(Some((command, body))),
            Ok(Message::Response {
                command, message, ..
            }) => {
                let summary = message
                    .map(|m| display(&Value::String(m)))
                    .unwrap_or_default();
                return Err(format!("调试器拒绝 {command} {summary}"));
            }
            Ok(Message::UnsupportedRequest { .. }) => {}
        }
        Ok(None)
    }

    fn response(&mut self, expected: &str, end: Instant) -> Result<Value, String> {
        while !self.ended {
            if let Some((command, result)) = self.receive(Some(end))? {
                if command != expected {
                    return Err("调试器应答顺序异常".into());
                }
                return Ok(result);
            }
        }
        Ok(Value::Null)
    }

    fn configure(&mut self, launch: &Launch, end: Instant) -> Result<(), String> {
        self.client
            .initialize("lldb-dap")
            .map_err(transport_error)?;
        let caps = self.response("initialize", end)?;
        if self.ended {
            return Err("调试器初始化中止".into());
        }
        let supports_done = caps["supportsConfigurationDoneRequest"] == true;
        self.check()?;
        let program = ordinary(&launch.program);
        self.client
            .launch(json!({
                "program":program,"cwd":program.parent(),"stopOnEntry":false,
                "disableASLR":false,"shellExpandArguments":false,"detachOnError":false,
            }))
            .map_err(transport_error)?;
        // Some adapters answer launch only after configurationDone. LLDB can
        // also send its initialized event after the launch response.
        #[derive(PartialEq)]
        enum Setup {
            Waiting,
            Sent,
            Verified,
            Done,
        }
        let mut setup = Setup::Waiting;
        let mut launched = false;
        while !(self.ended || launched && setup == Setup::Done) {
            if self.initialized && setup == Setup::Waiting {
                self.check()?;
                self.client
                    .set_breakpoints(
                        ordinary(&launch.source).to_str().ok_or("无效源码路径")?,
                        &launch.lines,
                    )
                    .map_err(transport_error)?;
                setup = Setup::Sent;
            }
            let Some((command, body)) = self.receive(Some(end))? else {
                continue;
            };
            match command.as_str() {
                "launch" => launched = true,
                "setBreakpoints" if setup == Setup::Sent => {
                    verify_breakpoints(&launch.lines, &body)?;
                    if supports_done {
                        self.check()?;
                        self.client.configuration_done().map_err(transport_error)?;
                        setup = Setup::Verified;
                    } else {
                        setup = Setup::Done;
                    }
                }
                "configurationDone" if setup == Setup::Verified => setup = Setup::Done,
                _ => return Err("调试器配置应答异常".into()),
            }
        }
        if matches!(setup, Setup::Waiting | Setup::Sent) {
            return Err("调试器在确认断点前退出".into());
        }
        Ok(())
    }

    fn run(&mut self, action: Action<'_>, thread: &mut i64) -> Result<Outcome, String> {
        self.check()?;
        let end = Instant::now() + CONTROL;
        match action {
            Action::Start(launch) => self.configure(launch, end)?,
            Action::Resume(step) => {
                let command = if step { "next" } else { "continue" };
                self.client
                    .request(command, json!({"threadId":*thread}))
                    .map_err(transport_error)?;
                self.response(command, end)?;
            }
        }
        while !self.ended && self.stopped.is_none() {
            self.receive(None)?;
        }
        if self.ended {
            return Ok(Outcome::Exited);
        }
        let snapshot = self.inspect(thread);
        if self.ended {
            return Ok(Outcome::Exited);
        }
        snapshot.map(Outcome::Paused)
    }

    fn inspect(&mut self, thread: &mut i64) -> Result<Pause, String> {
        let end = Instant::now() + CONTROL;
        let stop = self.stopped.take().ok_or("缺少暂停事件")?;
        *thread = if let Some(id) = stop["threadId"].as_i64() {
            id
        } else {
            self.client
                .request("threads", json!({}))
                .map_err(transport_error)?;
            self.response("threads", end)?["threads"][0]["id"]
                .as_i64()
                .ok_or("缺少调试线程")?
        };
        self.client
            .request(
                "stackTrace",
                json!({"threadId":*thread,"startFrame":0,"levels":MAX_FRAMES}),
            )
            .map_err(transport_error)?;
        let stack = self.response("stackTrace", end)?;
        let frames = stack["stackFrames"].as_array().ok_or("无效调用栈")?;
        let first = frames.first().ok_or("调用栈为空")?;
        let frame = first["id"].as_i64().ok_or("无效栈帧")?;
        let source = first["source"]["path"]
            .as_str()
            .map(PathBuf::from)
            .filter(|p| p.as_os_str().len() <= 4096 && local(p));
        let line = source_line(first);
        let frames = frames
            .iter()
            .take(MAX_FRAMES)
            .map(|item| {
                format!(
                    "{}    {}:{}",
                    display(&item["name"]),
                    display(&item["source"]["name"]),
                    source_line(item)
                )
            })
            .collect();
        self.client
            .request("scopes", json!({"frameId":frame}))
            .map_err(transport_error)?;
        let scopes = self.response("scopes", end)?;
        let mut variables = Vec::new();
        if let Some(reference) = local_scope(&scopes) {
            self.client
                .request(
                    "variables",
                    json!({"variablesReference":reference,"start":0,"count":MAX_VARIABLES}),
                )
                .map_err(transport_error)?;
            let data = self.response("variables", end)?;
            let items = data["variables"].as_array().ok_or("无效变量列表")?;
            for v in items.iter().take(MAX_VARIABLES) {
                variables.push(format!(
                    "{} = {}",
                    display(&v["name"]),
                    display(&v["value"])
                ));
            }
        }
        Ok(Pause {
            reason: display(&stop["reason"]),
            source,
            line,
            frames,
            variables,
        })
    }
}

fn source_line(frame: &Value) -> u32 {
    frame["line"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(0)
}

fn local_scope(body: &Value) -> Option<i64> {
    body["scopes"].as_array()?.iter().find(|scope| {
        scope["expensive"] != true
            && (scope["presentationHint"] == "locals"
                || scope["name"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case("locals")))
    })?["variablesReference"]
        .as_i64()
        .filter(|id| *id > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(dir: &Path) -> Launch {
        let source = dir.join("debug.rs");
        std::fs::write(&source, "fn main() {}").unwrap();
        let exe = std::env::current_exe().unwrap();
        Launch {
            adapter: exe.clone(),
            program: exe,
            source,
            lines: vec![1],
        }
    }

    #[test]
    fn verify_all_paths_and_one_based_lines_before_launch() {
        let dir = tempfile::tempdir().unwrap();
        let config = launch(dir.path());
        config.validate().unwrap();
        for lines in [
            vec![],
            vec![0],
            vec![1, u32::MAX],
            vec![1, 1],
            vec![2, 1],
            (1..=MAX_BREAKPOINTS as u32 + 1).collect(),
        ] {
            assert!(
                Launch {
                    lines,
                    ..config.clone()
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            Launch {
                adapter: "lldb-dap".into(),
                ..config.clone()
            }
            .validate()
            .is_err()
        );
        assert!(
            Launch {
                program: config.source.clone(),
                ..config.clone()
            }
            .validate()
            .is_err()
        );
        assert!(
            Launch {
                source: config.source.parent().unwrap().join("../src/debug.rs"),
                ..config
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn cancelled_start_does_not_validate_or_launch() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = launch(dir.path());
        config.lines.clear();
        let cancel = Arc::new(AtomicBool::new(true));
        assert!(matches!(Session::start_cancellable(config,cancel), Err(e) if e==CANCELLED));
    }

    #[test]
    fn every_requested_breakpoint_must_match_its_reply() {
        let first = json!({"verified":true,"line":3});
        let second = json!({"verified":true});
        let validate = |points: Value| verify_breakpoints(&[3, 8], &json!({"breakpoints":points}));
        assert!(validate(json!([first, second])).is_ok());
        for reply in [
            json!(null),
            json!([first]),
            json!([first, second, second]),
            json!([first, {}]),
            json!([first,{"verified":false}]),
            json!([first,{"verified":true,"line":9}]),
            json!([first,{"verified":true,"line":"8"}]),
        ] {
            assert!(validate(reply).is_err());
        }
    }

    #[test]
    fn never_expand_global_expensive_or_invalid_scopes() {
        let body = json!({"scopes":[
            {"name":"Globals","variablesReference":1},
            {"name":"Locals","expensive":true,"variablesReference":2},
            {"name":"Locals","variablesReference":0}
        ]});
        assert_eq!(local_scope(&body), None);
        assert_eq!(source_line(&json!({"line":-1})), 0);
        assert_eq!(source_line(&json!({"line":u64::MAX})), 0);
    }
}
