//! Trae HTTP 层：端点、UA、控制面响应信封。
//!
//! 分三套 UA（`provider-info/trae.md` §0）：对话用 `TraeClient/TTNet`（UA 是准入标签，
//! 换其他 UA 会按限流拒绝），控制面（登录/续期）用 Electron 桌面壳 UA，签到用 VSCode UA。

use crate::core::text::truncate_chars;
use serde::Deserialize;
use serde::de::DeserializeOwned;

pub const HOST_API5: &str = "https://api5-normal.mchost.guru";
pub const HOST_WEB: &str = "https://api.trae.cn";
pub const HOST_CONSOLE: &str = "https://www.trae.cn";

pub const CLIENT_ID: &str = "ono9krqynydwx5";
/// `x-app-version`（易变：随客户端版本递增）。
///
/// 来源: `resources/app/product.json` @ `"appVersion": "3.4.42"`（Linux x64 `2.3.122315`）。
pub const APP_VERSION: &str = "3.4.42";
/// `x-app-version-code`（易变）。
///
/// ⚠️ **官方客户端的 version-code 由服务端下发**，安装包里搜不到：
/// `extensions/ai-completion/dist/extension.js` @ `t["x-ide-version-code"]=o.xVersionCode.toString()`，
/// 取值来自 `getDomainConfig(region, scope)` 的 `versionCode`。
/// 当前 `20261124` 来自官方客户端抓包，且经真实目录接口验证仍能取到完整模型目录，
/// 故在拿到新的可信来源前**保持不变**（勿用 `product.json` 的 `traeVersionCode=20250325` 替换，
/// 那是旧值，实测会退化成只有 6 个旧模型）。
pub const APP_VERSION_CODE: &str = "20261124";
/// `x-ide-version`（易变）。
///
/// 来源: `resources/app/product.json` @ `"version": "1.107.1"`。
pub const IDE_VERSION: &str = "1.107.1";
/// `x-ide-version-code`（易变）。同 [`APP_VERSION_CODE`]，二者必须一起更新。
pub const IDE_VERSION_CODE: &str = "20261124";
/// 安装包版本（tronBuildVersion），授权页 `plugin_version` 字段用它。
///
/// 来源: `resources/app/product.json` @ `"tronBuildVersion": "2.3.122315"`。
pub const BUILD_VERSION: &str = "2.3.122315";

pub const UA_TTNET: &str = "TraeClient/TTNet";
pub const UA_VSCODE: &str = "VSCode 1.107.1 (Trae CN)";

/// 官方 slardarAid/app id，与设备品牌头同源（见解包 `ahaNet.slardarAid`）。
pub const DEVICE_BRAND: &str = "20216";
pub const IDE_VERSION_TYPE: &str = "stable";
pub const PACKAGE_TYPE: &str = "stable_cn";
pub const USER_REGION: &str = "CN";
pub const UA_ELECTRON: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) TraeCN/1.107.1 Chrome/142.0.7444.235 Electron/39.2.7 Safari/537.36";

/// 控制面响应信封（与 `/api/agent/v3/*` 的 `{"code":…}` 不同）。
#[derive(Debug, Deserialize)]
pub struct ControlEnvelope<T> {
    #[serde(rename = "ResponseMetadata", default)]
    pub metadata: Metadata,
    #[serde(rename = "Result", default = "Option::default")]
    pub result: Option<T>,
    /// 上游的成功标志。以 `Result` 字段是否存在为准，此字段仅存档。
    #[serde(default)]
    #[allow(dead_code)]
    pub success: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Metadata {
    #[serde(default)]
    pub error: Option<ControlError>,
    /// 上游 trace id，排查用；当前未记录到日志。
    #[serde(default)]
    #[allow(dead_code)]
    pub trace_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ControlError {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    /// 标准化错误码，与 `code` 冗余；展示用 `code`。
    #[serde(default)]
    #[allow(dead_code)]
    pub standard_code: Option<String>,
    /// 错误附加数据，当前未展示。
    #[serde(default)]
    #[allow(dead_code)]
    pub data: Option<serde_json::Value>,
}

impl ControlError {
    pub fn describe(&self) -> String {
        match (&self.code, &self.message) {
            (Some(c), Some(m)) => format!("{c} {m}"),
            (None, Some(m)) => m.clone(),
            (Some(c), None) => c.clone(),
            (None, None) => "未知控制面错误".to_string(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("网络请求失败: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("上游 HTTP {status}: {body}")]
    Status { status: u16, body: String },
    #[error("响应解析失败: {0}")]
    Decode(String),
    #[error("控制面错误: {0}")]
    Control(String),
}

/// 统一发请求并解 `ControlEnvelope`。
pub async fn post_control<B, R>(
    client: &reqwest::Client,
    url: &str,
    ua: &str,
    token: Option<&str>,
    body: &B,
) -> Result<R, HttpError>
where
    B: serde::Serialize + ?Sized,
    R: DeserializeOwned,
{
    let mut req = client
        .post(url)
        .header("user-agent", ua)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/plain, */*")
        .header("x-app-version", APP_VERSION)
        .header("x-app-version-code", APP_VERSION_CODE)
        .header("x-ide-version", IDE_VERSION)
        .header("x-ide-version-code", IDE_VERSION_CODE)
        .json(body);
    if let Some(t) = token {
        req = req.header("authorization", format!("Cloud-IDE-JWT {t}"));
    }

    let resp = req.send().await?;
    let status = resp.status().as_u16();
    let text = resp.text().await?;

    if !(200..300).contains(&status) {
        return Err(HttpError::Status { status, body: text });
    }

    let env: ControlEnvelope<R> = serde_json::from_str(&text)
        .map_err(|e| HttpError::Decode(format!("{e}; 原文={}", truncate_chars(&text, 300))))?;
    if let Some(err) = env.metadata.error {
        return Err(HttpError::Control(err.describe()));
    }
    match env.result {
        Some(r) => Ok(r),
        None => Err(HttpError::Decode(format!(
            "信封缺少 Result; 原文={}",
            truncate_chars(&text, 300)
        ))),
    }
}

/// 设备信息（`DeviceInfo`），登录与续期共用；字段顺序与官方客户端一致。
#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceInfo {
    #[serde(rename = "DeviceID")]
    pub device_id: String,
    #[serde(rename = "MachineID")]
    pub machine_id: String,
    #[serde(rename = "PlatformCode")]
    pub platform_code: &'static str,
    #[serde(rename = "DeviceType")]
    pub device_type: &'static str,
    #[serde(rename = "DeviceName")]
    pub device_name: String,
    #[serde(rename = "DeviceModel")]
    pub device_model: String,
    #[serde(rename = "ClientVersion")]
    pub client_version: &'static str,
    #[serde(rename = "DevicePublicKey")]
    pub device_public_key: String,
    #[serde(rename = "DeviceBrand")]
    pub device_brand: String,
    #[serde(rename = "DeviceCPU")]
    pub device_cpu: String,
    #[serde(rename = "OSInfo")]
    pub os_info: String,
    #[serde(rename = "OSVersion")]
    pub os_version: String,
}

impl DeviceInfo {
    pub fn build(device: &crate::providers::trae::device::Device) -> Result<Self, HttpError> {
        Ok(Self {
            device_id: device.device_id.clone(),
            machine_id: device.machine_id.clone(),
            platform_code: "IDE_PC",
            device_type: "PC",
            device_name: device.device_name.clone(),
            device_model: String::new(),
            client_version: APP_VERSION,
            device_public_key: device
                .public_key_pem()
                .map_err(|e| HttpError::Decode(format!("生成设备公钥失败: {e}")))?,
            device_brand: String::new(),
            device_cpu: device.device_cpu.clone(),
            os_info: os_name(),
            os_version: device.os_version.clone(),
        })
    }
}

/// `OSInfo`：官方取系统的 osName（Linux 即 `Linux`）。
pub fn os_name() -> String {
    std::env::consts::OS.to_string()
}

/// 共享的 HTTP 客户端（连接复用）。
///
/// 只设 `read_timeout`（两次数据到达的最大间隔）而非整体 `timeout`：
/// 对话是 SSE 长连接，长思考响应整体耗时可能远超 60s，用整体超时会中途断流。
pub fn client() -> Result<reqwest::Client, HttpError> {
    Ok(crate::core::http::client(
        crate::core::http::Spec::ua(UA_TTNET)
            .connect_timeout(30)
            .read_timeout(300),
    )?)
}
