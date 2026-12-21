//! Anonymous HTTPS only. Call on a worker, never on the GPUI thread.
use http_body_util::{BodyExt, Empty};
use hyper::{Request, StatusCode, Uri, body::Bytes, header};
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::{client::legacy::Client, rt::TokioExecutor};
use std::time::Duration;

pub(super) const API: &str = "https://api.github.com/repos/Gary-KU/Orion-Forge/releases/latest";
const OFFLINE: &str = "无法通过 HTTPS 访问 GitHub，请检查网络或在浏览器中打开发布页";
const REDIRECT: &str = "发布地址发生异常跳转，已停止下载";
const TIMEOUT: &str = "连接 GitHub 超时，未安装任何内容";
const IDLE: Duration = Duration::from_secs(15);

pub(super) fn status(code: StatusCode) -> Result<(), String> {
    match code {
        StatusCode::OK => Ok(()),
        StatusCode::NOT_FOUND => Err(
            "仓库可能为私有、尚无正式发布或文件已移除。请在浏览器登录 GitHub 后检查发布页".into(),
        ),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            Err("GitHub 拒绝匿名访问或请求已达限额。请在浏览器登录后查看发布页".into())
        }
        _ if code.is_redirection() => Err(REDIRECT.into()),
        _ => Err(format!("GitHub 返回 HTTP {}，无法确认更新", code.as_u16())),
    }
}

// Only the exact official release URL can initiate a redirect. Signed query
// parameters are opaque and must never be logged or forwarded to another host.
pub(super) fn redirect(value: &str) -> Result<Uri, String> {
    if value.len() > 8192
        || !value.starts_with("https://release-assets.githubusercontent.com/")
        || value.contains(['#', '\\'])
    {
        return Err(REDIRECT.into());
    }
    let uri: Uri = value.parse().map_err(|_| REDIRECT)?;
    let valid_path = uri
        .path()
        .strip_prefix("/github-production-release-asset/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(project, id)| {
            !project.is_empty()
                && project.len() <= 20
                && project.bytes().all(|b| b.is_ascii_digit())
                && id.len() == 36
                && id.bytes().enumerate().all(|(i, b)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                })
        });
    if !valid_path || uri.query().is_none_or(str::is_empty) {
        return Err(REDIRECT.into());
    }
    Ok(uri)
}

pub(super) fn fetch(
    url: &str,
    limit: u64,
    mut consume: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let metadata = url == API;
    if !metadata && !url.starts_with("https://github.com/Gary-KU/Orion-Forge/releases/download/") {
        return Err(REDIRECT.into());
    }
    if tokio::runtime::Handle::try_current().is_ok() {
        return Err("请在独立后台线程执行更新检查".into());
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "无法启动更新任务")?;
    let task = async {
        // The locked offline build contains ring only. Rustls 0.23.48+
        // deprecates this provider because it lacks post-quantum key exchange.
        // Keep this exception on the provider selection alone.
        #[expect(
            deprecated,
            reason = "ring is the only locked TLS provider for this preview"
        )]
        let provider = rustls::crypto::ring::default_provider();
        let connector = HttpsConnectorBuilder::new()
            .with_provider_and_native_roots(provider)
            .map_err(|_| "无法读取系统信任证书，已停止更新")?
            .https_only()
            .enable_http1()
            .build();
        let client = Client::builder(TokioExecutor::new())
            .http1_max_buf_size(64 * 1024)
            .retry_canceled_requests(false)
            .pool_max_idle_per_host(0)
            .build::<_, Empty<Bytes>>(connector);
        let mut uri: Uri = url.parse().map_err(|_| REDIRECT)?;
        let mut redirected = false;
        let response = loop {
            let mut builder = Request::get(uri)
                .header(
                    header::USER_AGENT,
                    concat!("ForgeTerm/", env!("CARGO_PKG_VERSION")),
                )
                .header(header::ACCEPT_ENCODING, "identity");
            if metadata {
                builder = builder
                    .header(header::ACCEPT, "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2026-03-10");
            }
            let request = builder.body(Empty::new()).map_err(|_| OFFLINE)?;
            let response = tokio::time::timeout(IDLE, client.request(request))
                .await
                .map_err(|_| TIMEOUT)?
                .map_err(|_| OFFLINE)?;
            if !metadata && !redirected && response.status() == StatusCode::FOUND {
                let mut values = response.headers().get_all(header::LOCATION).iter();
                let location = values
                    .next()
                    .filter(|_| values.next().is_none())
                    .and_then(|v| v.to_str().ok())
                    .ok_or(REDIRECT)?;
                uri = redirect(location)?;
                redirected = true;
                continue;
            }
            status(response.status())?;
            break response;
        };
        if response
            .headers()
            .get_all(header::CONTENT_ENCODING)
            .iter()
            .any(|v| v != "identity")
        {
            return Err("不支持压缩的更新响应".into());
        }
        let length = response
            .headers()
            .get(header::CONTENT_LENGTH)
            .map(|v| {
                v.to_str()
                    .ok()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or(super::BAD_SIZE)
            })
            .transpose()?;
        if length.is_some_and(|n| n > limit || (!metadata && n != limit)) {
            return Err(super::BAD_SIZE.into());
        }
        let mut body = response.into_body();
        let mut count = 0u64;
        while let Some(frame) = tokio::time::timeout(IDLE, body.frame())
            .await
            .map_err(|_| TIMEOUT)?
        {
            if let Ok(data) = frame.map_err(|_| OFFLINE)?.into_data() {
                count += data.len() as u64;
                if count > limit {
                    return Err(super::BAD_SIZE.into());
                }
                consume(&data)?;
            }
        }
        if (!metadata && count != limit) || length.is_some_and(|n| n != count) {
            return Err(super::BAD_SIZE.into());
        }
        Ok(())
    };
    let seconds = if metadata { 20 } else { 180 };
    let result =
        runtime.block_on(async { tokio::time::timeout(Duration::from_secs(seconds), task).await });
    // A platform DNS resolver can outlive cancellation. Do not hold the UI
    // executor's worker until an uncancellable system resolver returns.
    runtime.shutdown_background();
    result.map_err(|_| TIMEOUT)?
}
