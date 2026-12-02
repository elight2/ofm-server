//! AStudio 微信扫码登录（终端二维码）。
//!
//! 流程（与客户端 `astronAuth.ts` 一致）：
//! 1. 生成 8 位 `fd`，向 SSO 要二维码，拿到 `mp.weixin.qq.com` 图片地址；
//! 2. 下载二维码 JPEG → 解码文本 → 重新渲染成终端方块图，供手机扫码；
//! 3. 每 2s 轮询 `scanlogin/uids`（`code:-1` 未扫；`code:0` 已扫出账号）；
//! 4. 多账号时终端选择其一；
//! 5. 用 `ssoSessionId` 走 `userInfo → auth/bearer-token → init-app` 换取模型
//!    Bearer 令牌并落盘。
//!
//! 二维码 60s 过期，过期自动换新。

use std::io::{self, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use super::credential::{self, Credential};
use super::{AUTH_BASE, SSO_BASE, STUDIO_VERSION, qr};

/// 轮询间隔。
const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// 单个二维码有效期（与服务端 `ASTRON_WECHAT_QR_EXPIRES_MS` 一致）。
const QR_TTL: Duration = Duration::from_secs(60);
/// 二维码图片下载用的 UA（`mp.weixin.qq.com` 只认常规浏览器 UA）。
const IMAGE_UA: &str = "Mozilla/5.0";
/// 生成 `fd` 的字符表（与服务端一致）。
const FD_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTWXYZabcdefhijkmnprstwxyz2345678";

/// 登录入口。
pub async fn login(root: std::path::PathBuf) -> Result<()> {
    println!("[astudio] 使用微信扫码登录（二维码直接显示在终端）");
    println!();

    let client = crate::core::http::client(crate::core::http::Spec {
        user_agent: Some("ofm-server/astudio"),
        timeout: Some(Duration::from_secs(20)),
        connect_timeout: Some(Duration::from_secs(10)),
        ..Default::default()
    })
    .context("构建 HTTP 客户端失败")?;

    // 外层循环：一次二维码过期后重新生成。
    loop {
        let fd = random_fd();
        let image_url = create_qr(&client, &fd).await?;

        println!("[astudio] 请用微信扫描下方二维码：");
        println!();
        display_qr(&client, &image_url).await;
        println!();
        println!("[astudio] 二维码 60 秒内有效，扫完后请在微信里确认...");

        match wait_for_scan(&client, &fd).await? {
            ScanOutcome::Expired => {
                println!("[astudio] 二维码已过期，正在刷新...");
                println!();
                continue;
            }
            ScanOutcome::Account(account) => {
                println!();
                println!(
                    "[astudio] 已扫码（账号 {}），正在登录...",
                    account.display()
                );
                let cred = complete_login(&client, &account).await?;
                cred.store(&root).map_err(|e| anyhow::anyhow!("{e}"))?;
                print_success(&root, &cred);
                return Ok(());
            }
        }
    }
}

/// 已扫码解析出的账号。
struct ScannedAccount {
    uid: String,
    sso_session_id: String,
    username: Option<String>,
}

impl ScannedAccount {
    fn display(&self) -> String {
        self.username.clone().unwrap_or_else(|| self.uid.clone())
    }
}

enum ScanOutcome {
    /// 二维码过期，未扫到账号。
    Expired,
    /// 已扫到一个账号。
    Account(ScannedAccount),
}

/// 轮询 `scanlogin/uids` 直到扫到账号或二维码过期。
///
/// 多账号时在终端让用户选择。
async fn wait_for_scan(client: &reqwest::Client, fd: &str) -> Result<ScanOutcome> {
    let deadline = tokio::time::Instant::now() + QR_TTL;
    loop {
        if tokio::time::Instant::now() >= deadline {
            return Ok(ScanOutcome::Expired);
        }
        tokio::time::sleep(POLL_INTERVAL).await;

        let url = sso_url(&format!("SSOService/wx/scanlogin/uids?fd={fd}"));
        let payload = sso_json(client, reqwest::Method::GET, &url, None).await?;
        let code = payload.get("code").and_then(Value::as_i64).unwrap_or(0);

        if code == -1 {
            continue; // 未扫码。
        }
        if code != 0 {
            bail!(
                "微信登录轮询失败: {}",
                message_of(&payload).unwrap_or_else(|| format!("code {code}"))
            );
        }

        let data = payload.get("data").cloned().unwrap_or(Value::Null);
        let accounts = parse_scan_accounts(&data);

        if accounts.is_empty() {
            // 已扫码但该微信未绑定任何星辰账号。
            println!("[astudio] 该微信尚未绑定星辰账号，请先在客户端绑定后再扫码。");
            continue;
        }

        let chosen = if accounts.len() == 1 {
            accounts.into_iter().next().unwrap()
        } else {
            select_account(accounts)?
        };
        return Ok(ScanOutcome::Account(chosen));
    }
}

/// 从轮询 `data` 解析账号列表（含 `ssoUrl` 回退）。
fn parse_scan_accounts(data: &Value) -> Vec<ScannedAccount> {
    let Some(list) = data.get("infoList").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in list {
        let mut uid = entry
            .get("uid")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let mut sso = entry
            .get("ssoSessionId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if (uid.is_empty() || sso.is_empty())
            && let Some(sso_url) = entry.get("ssoUrl").and_then(Value::as_str)
            && let Ok(parsed) = url::Url::parse(sso_url)
        {
            for (k, v) in parsed.query_pairs() {
                match k.as_ref() {
                    "account_id" if uid.is_empty() => uid = v.trim().to_string(),
                    "ssoSessionId" if sso.is_empty() => sso = v.trim().to_string(),
                    _ => {}
                }
            }
        }
        if uid.is_empty() || sso.is_empty() {
            continue;
        }
        let username = entry
            .get("username")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        out.push(ScannedAccount {
            uid,
            sso_session_id: sso,
            username,
        });
    }
    out
}

/// 终端多账号选择。
fn select_account(accounts: Vec<ScannedAccount>) -> Result<ScannedAccount> {
    println!("[astudio] 该微信绑定了多个账号，请选择：");
    for (i, a) in accounts.iter().enumerate() {
        println!("  {}. {}（{}）", i + 1, a.display(), a.uid);
    }
    loop {
        let pick = read_line(&format!("请输入序号 [1-{}]: ", accounts.len()))?;
        if let Ok(n) = pick.trim().parse::<usize>()
            && n >= 1
            && n <= accounts.len()
        {
            return Ok(accounts.into_iter().nth(n - 1).unwrap());
        }
        println!("输入无效，请重试。");
    }
}

/// 用 `ssoSessionId` 完成登录：`userInfo → bearer-token → init-app`，返回凭证。
async fn complete_login(client: &reqwest::Client, account: &ScannedAccount) -> Result<Credential> {
    let token = account.sso_session_id.clone();
    let cookie = cookie_header(&account.uid, &token, Some(&account.sso_session_id));

    // 1. 补全 uid / mobile（SSO 只给了 account_id）。
    let identity = auth_get(client, "userInfo", &cookie).await?;
    let info = identity.get("userInfo").cloned().unwrap_or(Value::Null);
    let uid = info
        .get("uid")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .context("登录响应缺少 uid")?;
    let mobile = info
        .get("mobile")
        .or_else(|| info.get("telephone"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // 2. 换模型 Bearer 令牌。
    let bearer_payload = auth_post(client, "auth/bearer-token", &cookie).await?;
    let model_bearer_token = bearer_payload
        .get("data")
        .and_then(|d| d.get("modelBearerToken"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .context("未获得模型令牌（auth/bearer-token 无 modelBearerToken）")?;
    let exp = credential::model_bearer_exp(&model_bearer_token)
        .context("模型令牌格式非法（非 HS256 JWT）")?;

    // 3. 初始化租户应用（拿到封禁状态）。
    let init = auth_post(client, "tenant-app/v2/init-app", &cookie).await?;
    let banned = init.get("banned").and_then(Value::as_bool).unwrap_or(false);
    if banned {
        bail!("该账号已被封禁，无法使用");
    }

    Ok(Credential {
        account_id: account.uid.clone(),
        uid,
        token,
        sso_session_id: Some(account.sso_session_id.clone()),
        model_bearer_token,
        model_bearer_exp: Some(exp),
        nickname: account.username.clone(),
        mobile,
        login_method: "wechat".to_string(),
        logged_in_at: credential::now_millis(),
    })
}

// ---------- HTTP 辅助 ----------

/// 账号网关 `Cookie` 头（`ssoSessionId` 两种拼写都带，见客户端 `cookieHeader`）。
fn cookie_header(account_id: &str, token: &str, sso: Option<&str>) -> String {
    let mut parts = Vec::new();
    if let Some(sso) = sso {
        parts.push(format!("ssoSessionId={sso}"));
        parts.push(format!("sso_sessionid={sso}"));
    }
    parts.push(format!("account_id={account_id}"));
    parts.push(format!("token={token}"));
    parts.join("; ")
}

/// 给请求加客户端身份头（`clientType`/`studioVersion`/`clientVersion`）。
fn with_identity(rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    let client_type = if cfg!(target_os = "macos") {
        "22"
    } else {
        "21"
    };
    rb.header("clientType", client_type)
        .header("studioVersion", STUDIO_VERSION)
        .header("clientVersion", STUDIO_VERSION)
        .header("Accept", "application/json")
}

/// `GET {AUTH_BASE}{path}`（带 Cookie），返回 unwrap 后的 `data`。
async fn auth_get(client: &reqwest::Client, path: &str, cookie: &str) -> Result<Value> {
    let url = format!("{AUTH_BASE}{path}");
    let rb = with_identity(client.get(&url).header("Cookie", cookie));
    let resp = rb.send().await.context("请求账号网关失败")?;
    read_unwrapped(resp, path).await
}

/// `POST {AUTH_BASE}{path}`（带 Cookie，无 body），返回**原始** JSON（含 flag/code）。
async fn auth_post(client: &reqwest::Client, path: &str, cookie: &str) -> Result<Value> {
    let url = format!("{AUTH_BASE}{path}");
    let rb = with_identity(client.post(&url).header("Cookie", cookie));
    let resp = rb.send().await.context("请求账号网关失败")?;
    read_raw(resp, path).await
}

async fn read_unwrapped(resp: reqwest::Response, path: &str) -> Result<Value> {
    let raw = read_raw(resp, path).await?;
    unwrap_envelope(&raw)
}

async fn read_raw(resp: reqwest::Response, path: &str) -> Result<Value> {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let value: Value = serde_json::from_str(&text)
        .with_context(|| format!("账号网关 `{path}` 返回非 JSON（HTTP {status}）"))?;
    if !status.is_success() {
        bail!(
            "账号网关 `{path}` 失败（HTTP {status}）: {}",
            message_of(&value).unwrap_or_else(|| text.trim().to_string())
        );
    }
    Ok(value)
}

/// 按客户端 `unwrapEnvelope` 语义解包：`code` 非 0 抛错，否则取 `data`（无则整体）。
fn unwrap_envelope(v: &Value) -> Result<Value> {
    if let Some(code) = v.get("code") {
        let ok = code.as_i64() == Some(0) || code.as_str() == Some("0");
        if !ok {
            bail!(
                "账号网关返回错误: {}",
                message_of(v).unwrap_or_else(|| format!("code {code}"))
            );
        }
    }
    Ok(v.get("data").cloned().unwrap_or_else(|| v.clone()))
}

/// 取信封里的人话错误（`message`/`msg`/`error`/`desc`）。
fn message_of(v: &Value) -> Option<String> {
    for key in ["message", "msg", "error", "desc"] {
        if let Some(s) = v.get(key).and_then(Value::as_str)
            && !s.trim().is_empty()
        {
            return Some(s.trim().to_string());
        }
    }
    None
}

// ---------- 微信 SSO ----------

fn sso_url(path: &str) -> String {
    format!("{SSO_BASE}{path}")
}

/// 向 SSO 发请求并返回原始 JSON（`code`/`flag`/`data`）。
async fn sso_json(
    client: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    body: Option<reqwest::Body>,
) -> Result<Value> {
    let mut rb = client
        .request(method, url)
        .header("Accept", "application/json")
        .header("X-Requested-With", "XMLHttpRequest")
        .header("clientVersion", STUDIO_VERSION);
    if let Some(body) = body {
        rb = rb.body(body);
    }
    let resp = rb.send().await.context("请求微信 SSO 失败")?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let value: Value = serde_json::from_str(&text)
        .with_context(|| format!("微信 SSO 返回非 JSON（HTTP {status}）"))?;
    if !status.is_success() {
        bail!(
            "微信 SSO 请求失败（HTTP {status}）: {}",
            message_of(&value).unwrap_or_else(|| text.trim().to_string())
        );
    }
    Ok(value)
}

/// 生成二维码，返回图片 URL。
async fn create_qr(client: &reqwest::Client, fd: &str) -> Result<String> {
    let url = sso_url(&format!("SSOService/wx/scanlogin/qrcode?fd={fd}"));
    let payload = sso_json(client, reqwest::Method::GET, &url, None).await?;
    let code = payload.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code != 0 {
        bail!(
            "生成微信登录二维码失败: {}",
            message_of(&payload).unwrap_or_else(|| format!("code {code}"))
        );
    }
    payload
        .get("data")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .context("生成微信登录二维码失败：响应无图片地址")
}

/// 下载二维码图片并在终端显示。解码失败时打印链接作为兜底。
async fn display_qr(client: &reqwest::Client, image_url: &str) {
    match client
        .get(image_url)
        .header("User-Agent", IMAGE_UA)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => match resp.bytes().await {
            Ok(bytes) => match qr::decode_qr_text(&bytes) {
                Some(text) => match qr::render_terminal(&text) {
                    Some(art) => println!("{art}"),
                    None => fallback_link(image_url),
                },
                None => fallback_link(image_url),
            },
            Err(_) => fallback_link(image_url),
        },
        _ => fallback_link(image_url),
    }
}

fn fallback_link(image_url: &str) {
    println!("[astudio] 无法在终端渲染二维码，请手动打开图片扫码：");
    println!("  {image_url}");
}

// ---------- 杂项 ----------

/// 生成 8 位 `fd`。
fn random_fd() -> String {
    let mut buf = [0u8; 8];
    if getrandom::fill(&mut buf).is_err() {
        // 随机源不可用时退化为时间派生，仍是合法 8 位。
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for (i, b) in buf.iter_mut().enumerate() {
            *b = (nanos >> (i * 8)) as u8;
        }
    }
    buf.iter()
        .map(|b| FD_ALPHABET[(*b as usize) % FD_ALPHABET.len()] as char)
        .collect()
}

fn print_success(root: &std::path::Path, cred: &Credential) {
    println!();
    println!("[astudio] 登录成功");
    println!(
        "  账号: {}",
        cred.nickname.clone().unwrap_or_else(|| cred.uid.clone())
    );
    println!("  uid: {}", cred.uid);
    let exp = cred
        .model_bearer_exp
        .map(crate::core::fmt_secs)
        .unwrap_or_else(|| "未知".to_string());
    println!("  模型令牌到期时间: {exp}");
    println!(
        "  凭证已保存到: {}",
        crate::core::paths::credential_path(root, super::ID).display()
    );
}

/// 读一行输入（`prompt` 后等待回车）。
fn read_line(prompt: &str) -> Result<String> {
    print!("{prompt}");
    io::stdout().flush().context("刷新 stdout 失败")?;
    let mut input = String::new();
    io::stdin().read_line(&mut input).context("读取输入失败")?;
    Ok(input.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fd_长度与字符集() {
        let fd = random_fd();
        assert_eq!(fd.chars().count(), 8);
        assert!(fd.bytes().all(|b| FD_ALPHABET.contains(&b)));
    }

    #[test]
    fn cookie_含两种_sso_拼写() {
        let c = cookie_header("acc", "tok", Some("sso"));
        assert!(c.contains("ssoSessionId=sso"));
        assert!(c.contains("sso_sessionid=sso"));
        assert!(c.contains("account_id=acc"));
        assert!(c.contains("token=tok"));
        // 无 sso 时不应出现 sso 键。
        let c2 = cookie_header("acc", "tok", None);
        assert!(!c2.contains("ssoSessionId"));
    }

    #[test]
    fn 解包_code_0_取_data() {
        let v: Value =
            serde_json::from_str(r#"{"code":0,"flag":true,"data":{"banned":false}}"#).unwrap();
        assert_eq!(unwrap_envelope(&v).unwrap()["banned"], Value::Bool(false));
        let v: Value = serde_json::from_str(r#"{"code":"0","data":"x"}"#).unwrap();
        assert_eq!(unwrap_envelope(&v).unwrap(), Value::String("x".into()));
    }

    #[test]
    fn 解包_非零_code_报错() {
        let v: Value = serde_json::from_str(r#"{"code":80000,"desc":"登录异常"}"#).unwrap();
        let err = unwrap_envelope(&v).unwrap_err().to_string();
        assert!(err.contains("登录异常"), "{err}");
    }

    #[test]
    fn 解析账号列表含_sso_url_回退() {
        let data: Value = serde_json::from_str(
            r#"{"headimgurl":"http://a/x.png","infoList":[{"username":"张三","ssoUrl":"https://sso.xfyun.cn/login/setcookies?account_id=100&ssoSessionId=S1"}]}"#,
        )
        .unwrap();
        let accounts = parse_scan_accounts(&data);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].uid, "100");
        assert_eq!(accounts[0].sso_session_id, "S1");
        assert_eq!(accounts[0].username.as_deref(), Some("张三"));
    }
}
