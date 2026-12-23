//! `/api/agent/v3/*` 请求体加密（AES-256-GCM）。
//!
//! 官方客户端（Linux x64 3.4.42 / harness 2.3.122315）对 `/api/agent/v3/*` 的请求体
//! 全部加密，明文 JSON 会被拒（`400 {"error":"base64 decode failed"}`），
//! 缺 `x-request-pin`/`x-requested-at` 头会被拒
//! （`400 {"error":"x-request-pin or x-requested-at is empty"}`）。
//!
//! 协议（逆向 `libharness.so` + 运行时打点 + 抓包解密验证）：
//!
//! * 主密钥 32 字节固定：`BASE_KEY`（`0x11d64ae0` 处 getrandom(8) XOR 前 8 字节）。
//! * 每次请求随机 8 字节 `pin`，其小写 hex（16 字符）即 `x-request-pin` 头。
//! * 实际密钥 = `BASE_KEY`，前 8 字节与 `pin` 逐字节 XOR（后 24 字节不变）。
//! * 12 字节随机 nonce。
//! * **AAD = `x-requested-at` 头的字符串值**（十进制秒数），不参与加密但要参与认证。
//! * 请求体 = base64( `nonce`(12) || ciphertext || tag(16) )，标准 base64 带填充。
//! * `x-requested-at-ms` 为毫秒时间戳，与 `x-requested-at` 同一秒。
//!
//! 同一会话的其它加密端点（`create_agent_task` / `workflow/start` /
//! `query_history_state` / `commit_toolcall_result` / `sync_history_state`）规则完全一致，
//! 仅 body 明文不同。

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::Engine as _;

use crate::core::provider::ProviderError;

/// 固定主密钥（32 字节）。
///
/// 来源：`libharness.so` 的 AES-256-GCM 加密函数在调用 `getrandom(8)` 后把随机值
/// XOR 进前 8 字节，XOR 还原后得到该常量（多请求比对一致）。
const BASE_KEY: [u8; 32] = [
    0x61, 0x95, 0xf2, 0x4c, 0xa4, 0xd4, 0x30, 0xf8, 0xa4, 0x83, 0x3d, 0xe7, 0xdb, 0x8d, 0xac, 0x37,
    0xd1, 0x48, 0xa0, 0x84, 0xe7, 0x46, 0x4a, 0x35, 0x1f, 0xfa, 0x68, 0x58, 0x5c, 0x16, 0xb9, 0x55,
];

/// 一次请求的加密参数（pin / 时间戳），并据此生成加密后的请求体。
///
/// 每次请求（含重试）都要重新生成：pin 和 requested-at 都参与认证，不能复用。
#[derive(Debug, Clone)]
pub struct Stamp {
    pin: [u8; 8],
    at_ms: u64,
}

impl Stamp {
    /// 生成新的 pin 与当前时间戳。
    pub fn generate() -> Result<Self, ProviderError> {
        let mut pin = [0u8; 8];
        getrandom::fill(&mut pin)
            .map_err(|e| ProviderError::Other(format!("生成请求 pin 失败: {e}")))?;
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| ProviderError::Other(format!("读取系统时间失败: {e}")))?
            .as_millis() as u64;
        Ok(Self { pin, at_ms: ms })
    }

    /// `x-request-pin` 的值：pin 的小写 hex（16 字符）。
    pub fn pin_hex(&self) -> String {
        crate::core::text::hex_lower(&self.pin)
    }

    /// `x-requested-at` 的值：十进制秒数（也是加密的 AAD）。
    pub fn at_secs(&self) -> u64 {
        self.at_ms / 1000
    }

    /// `x-requested-at-ms` 的值：十进制毫秒数。
    pub fn at_ms(&self) -> u64 {
        self.at_ms
    }

    /// 加密请求体，返回可直接放进 HTTP body 的 base64 字符串。
    pub fn encrypt(&self, plain: &[u8]) -> Result<String, ProviderError> {
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce)
            .map_err(|e| ProviderError::Other(format!("生成请求 nonce 失败: {e}")))?;
        let key = key_for_pin(&self.pin);
        let cipher = Aes256Gcm::new_from_slice(&key)
            .map_err(|e| ProviderError::Other(format!("构造密钥失败: {e}")))?;
        // AAD 是 x-requested-at 头的十进制秒数字符串（不含任何前缀）。
        let aad = self.at_secs().to_string();
        let ct = cipher
            .encrypt(
                nonce12(&nonce),
                Payload {
                    msg: plain,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|e| ProviderError::Other(format!("加密请求体失败: {e}")))?;
        let mut out = Vec::with_capacity(12 + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(base64::engine::general_purpose::STANDARD.encode(out))
    }
}

/// 12 字节切片 → AES-GCM 的 nonce 引用。
fn nonce12(bytes: &[u8]) -> &Nonce<aes_gcm::aes::cipher::consts::U12> {
    <&Nonce<aes_gcm::aes::cipher::consts::U12>>::try_from(bytes).expect("nonce 须为 12 字节")
}

/// 由 pin 派生本次请求的实际 AES-256-GCM 密钥：`BASE_KEY` 前 8 字节与 pin 逐字节 XOR。
fn key_for_pin(pin: &[u8; 8]) -> [u8; 32] {
    let mut key = BASE_KEY;
    for (k, p) in key.iter_mut().zip(pin) {
        *k ^= *p;
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex8(s: &str) -> [u8; 8] {
        let mut out = [0u8; 8];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).expect("hex");
        }
        out
    }

    /// 用 `key_for_pin` 解密，验证抓包向量（钉死协议：pin 派生 key / AAD / 布局）。
    fn open(pin: &[u8; 8], at: &str, body_b64: &str) -> Vec<u8> {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(body_b64)
            .expect("b64");
        let nonce = nonce12(&raw[..12]);
        let key = key_for_pin(pin);
        let cipher = Aes256Gcm::new_from_slice(&key).expect("key");
        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: &raw[12..],
                    aad: at.as_bytes(),
                },
            )
            .expect("decrypt")
    }

    /// 真实抓包（2026-12-23 `/api/agent/v3/sync_history_state`）。
    const CAP_PIN: &str = "32b5d3e892b71eef";
    const CAP_AT: &str = "1798007965";
    const CAP_BODY: &str = "ASJ00v+OGQGimzDOejACVALMo6LYPmjpTg2F1mjaaHpFdzPibda2o1o/nWOAHtKSWJzMOZaNqF2UKZ/25wAUnIGpJYCjaTQocBVFSRod9ApZWRGIKYLYVm4sVjWvDTlL7mwO8f0yR5NZmhrhXeC9GlnjeNRicaipY+s=";
    const CAP_PLAIN: &str = r#"{"received":["6b2b6c8f5c3b1a29490aec8a","6b2b6c923e2e8d9cbecf49a0"],"deleted":[],"missing":[]}"#;

    #[test]
    fn key_derivation_prefix_xor() {
        let pin = hex8(CAP_PIN);
        let key = key_for_pin(&pin);
        assert_ne!(&key[..8], &BASE_KEY[..8]);
        assert_eq!(&key[8..], &BASE_KEY[8..]);
        assert_eq!(crate::core::text::hex_lower(&key[..8]), "532021a436632e17");
    }

    #[test]
    fn decrypt_captured_request() {
        let plain = open(&hex8(CAP_PIN), CAP_AT, CAP_BODY);
        assert_eq!(String::from_utf8(plain).unwrap(), CAP_PLAIN);
    }

    #[test]
    fn encrypt_roundtrip() {
        let st = Stamp::generate().expect("stamp");
        let plain = br#"{"hello":"world"}"#;
        let b64 = st.encrypt(plain).expect("encrypt");
        let at = st.at_secs().to_string();
        let dec = open(&hex8(&st.pin_hex()), &at, &b64);
        assert_eq!(dec, plain);
        // 时间戳一致：秒与毫秒同源。
        assert_eq!(st.at_ms(), st.at_secs() * 1000 + st.at_ms() % 1000);
    }
}
