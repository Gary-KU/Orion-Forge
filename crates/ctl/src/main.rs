//! Dual-mode CLI and MCP stdio server for ForgeTerm diagnostics & control.
mod client;
mod mcp;

use client::Client;
use serde_json::{Value, json};
use std::{
    env,
    io::{self, Write},
    process::ExitCode,
};

enum Command {
    Help,
    Mcp,
    Call { method: String, params: Value },
}

fn usage() -> &'static str {
    "用法：forgeterm-ctl [--pipe <endpoint>] <命令> [参数]\n\
\n\
命令：\n\
  mcp                          启动 MCP stdio JSON-RPC 2.0 服务\n\
  ping                         检查 ForgeTerm 诊断通道状态\n\
  state                        查看工作区状态摘要\n\
  terminal                     查看当前终端快照\n\
  editor                       查看当前编辑器快照\n\
  prefs                        查看当前偏好设置\n\
  f12-trace                    查看 F12 跳转追踪记录\n\
  events                       查看近期诊断事件\n\
  layout                       查看窗口与面板布局\n\
  screenshot                   截取 ForgeTerm 主窗口\n\
  call <method> [json-params]  调用任意诊断或控制方法\n\
\n\
选项：\n\
  --pipe <endpoint>            覆盖 diag-active.json 中的管道或套接字地址\n\
  -h, --help                   显示帮助信息\n"
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<(Option<String>, Command), String> {
    let mut pipe: Option<String> = None;
    let mut positional: Vec<String> = Vec::new();
    let mut iter = args.into_iter();
    let mut stop_flags = false;

    while let Some(arg) = iter.next() {
        if !stop_flags {
            if arg == "--" {
                stop_flags = true;
                continue;
            }
            if arg == "-h" || arg == "--help" {
                return Ok((pipe, Command::Help));
            }
            if arg == "--pipe" {
                let value = iter
                    .next()
                    .ok_or_else(|| "选项 --pipe 缺少参数 <endpoint>".to_string())?;
                if value.trim().is_empty() {
                    return Err("选项 --pipe 的地址不能为空".to_string());
                }
                pipe = Some(value);
                continue;
            }
            if let Some(value) = arg.strip_prefix("--pipe=") {
                if value.trim().is_empty() {
                    return Err("选项 --pipe 的地址不能为空".to_string());
                }
                pipe = Some(value.to_string());
                continue;
            }
        }
        positional.push(arg);
    }

    let Some(cmd) = positional.first().map(String::as_str) else {
        return Ok((pipe, Command::Help));
    };

    let command = match cmd {
        "mcp" => {
            if positional.len() > 1 {
                return Err("子命令 mcp 不接受额外参数".to_string());
            }
            Command::Mcp
        }
        "ping" => no_extra_args(&positional, "ping")?,
        "state" => no_extra_args(&positional, "state")?,
        "terminal" => no_extra_args(&positional, "terminal")?,
        "editor" => no_extra_args(&positional, "editor")?,
        "prefs" => no_extra_args(&positional, "prefs")?,
        "f12-trace" => no_extra_args_mapped(&positional, "f12-trace", "f12_trace")?,
        "events" => no_extra_args(&positional, "events")?,
        "layout" => no_extra_args(&positional, "layout")?,
        "screenshot" => no_extra_args(&positional, "screenshot")?,
        "call" => {
            let method = positional
                .get(1)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "用法：forgeterm-ctl call <method> [json-params]".to_string())?
                .clone();
            if positional.len() > 3 {
                return Err("子命令 call 最多接受 <method> 与 [json-params] 两个参数".to_string());
            }
            let params = match positional.get(2) {
                None => json!({}),
                Some(raw) => serde_json::from_str::<Value>(raw)
                    .map_err(|e| format!("参数 JSON 解析失败：{e}"))?,
            };
            Command::Call { method, params }
        }
        other => {
            return Err(format!(
                "未知子命令：{other}。请运行 forgeterm-ctl --help 查看可用命令。"
            ));
        }
    };

    Ok((pipe, command))
}

fn no_extra_args(positional: &[String], name: &'static str) -> Result<Command, String> {
    no_extra_args_mapped(positional, name, name)
}

fn no_extra_args_mapped(
    positional: &[String],
    cli_name: &str,
    method: &str,
) -> Result<Command, String> {
    if positional.len() > 1 {
        return Err(format!("子命令 {cli_name} 不接受额外参数"));
    }
    Ok(Command::Call {
        method: method.to_string(),
        params: json!({}),
    })
}

fn print_json(value: &Value) -> Result<(), String> {
    let mut text =
        serde_json::to_string_pretty(value).map_err(|e| format!("格式化 JSON 失败：{e}"))?;
    text.push('\n');
    let stdout = io::stdout();
    let mut out = stdout.lock();
    if let Err(err) = out.write_all(text.as_bytes()).and_then(|_| out.flush()) {
        if err.kind() == io::ErrorKind::BrokenPipe {
            return Ok(());
        }
        return Err(format!("写入输出失败：{err}"));
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let (pipe, command) = parse_args(env::args().skip(1))?;
    let client = Client::new(pipe);
    match command {
        Command::Help => {
            let stdout = io::stdout();
            let mut out = stdout.lock();
            let _ = out.write_all(usage().as_bytes()).and_then(|_| out.flush());
            Ok(())
        }
        Command::Mcp => mcp::run_stdio(&client),
        Command::Call { method, params } => {
            let value = client.call(&method, params)?;
            print_json(&value)
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(io::stderr(), "{err}");
            ExitCode::FAILURE
        }
    }
}
