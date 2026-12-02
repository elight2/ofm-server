//! 模型目录 `GET {ASTRON_CODE_API}/api/v1/model-manager/models`。
//!
//! 响应：`{"code":0,"message":"success","data":{"models":[{...}]}}`
//! （见 `provider-info/astudio.md` §模型列表）。
//!
//! # 过滤规则
//!
//! * 只保留 `supported_in_api == true`：目录里可能有仅供桌面端、不能走 API 的模型。
//! * 只保留 `visibility == "list"`：其余（如 `hidden`）是内部/隐藏模型，不对外。
//! * 每条用 `slug` 作对外模型名（即 `/responses` 的 `model` 取值），`display_name`
//!   仅作展示。上游**无计费倍率字段**，`rate` 恒为 `None`。

use serde_json::Value;

use crate::core::provider::ModelInfo;

/// 解析模型目录响应（整体响应体，含信封）。
pub fn parse_models(data: &Value) -> Vec<ModelInfo> {
    // 外层信封：`data.models`；容错直接给 `models` 数组或裸数组。
    let items = data
        .get("data")
        .and_then(|d| d.get("models"))
        .or_else(|| data.get("models"))
        .or(Some(data))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();

    let mut out: Vec<ModelInfo> = Vec::new();
    for item in items {
        let Some(slug) = item.get("slug").and_then(Value::as_str) else {
            continue;
        };
        let slug = slug.trim();
        if slug.is_empty() || !is_listable(item) {
            continue;
        }
        if out.iter().any(|m| m.model == slug) {
            continue;
        }
        out.push(ModelInfo {
            model: slug.to_string(),
            display_name: item
                .get("display_name")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            rate: None,
        });
    }
    out
}

/// 是否对外可用：`supported_in_api` 为真且 `visibility == "list"`。
///
/// 字段缺失时按可用处理（容错：上游若省略，不因缺字段而误删）。
fn is_listable(item: &Value) -> bool {
    let in_api = item
        .get("supported_in_api")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let visible = item
        .get("visibility")
        .and_then(Value::as_str)
        .map(|v| v == "list")
        .unwrap_or(true);
    in_api && visible
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真实响应（已删减无关字段）。
    const REAL: &str = r#"{
      "code": 0, "message": "success",
      "data": { "models": [
        {"slug":"xopglm52","display_name":"GLM-5.2","visibility":"list","supported_in_api":true},
        {"slug":"xdeepseek-flash-in","display_name":"DeepSeek-V4.1-Flash","visibility":"list","supported_in_api":true,"input_modalities":["text","image"]},
        {"slug":"hidden-model","display_name":"Hidden","visibility":"hidden","supported_in_api":true},
        {"slug":"desktop-only","display_name":"Desktop","visibility":"list","supported_in_api":false},
        {"slug":"","display_name":"NoSlug","visibility":"list","supported_in_api":true}
      ]}
    }"#;

    #[test]
    fn 只保留对外可用模型() {
        let v: Value = serde_json::from_str(REAL).unwrap();
        let ids: Vec<String> = parse_models(&v).into_iter().map(|m| m.model).collect();
        assert_eq!(ids, ["xopglm52", "xdeepseek-flash-in"]);
    }

    #[test]
    fn 保留展示名且无倍率() {
        let v: Value = serde_json::from_str(REAL).unwrap();
        let models = parse_models(&v);
        assert_eq!(models[0].display_name.as_deref(), Some("GLM-5.2"));
        assert!(models.iter().all(|m| m.rate.is_none()));
    }

    #[test]
    fn 同slug去重() {
        let v = serde_json::json!({"data":{"models":[
            {"slug":"a"},{"slug":"a"}
        ]}});
        assert_eq!(parse_models(&v).len(), 1);
    }

    #[test]
    fn 字段缺失按可用处理() {
        let v = serde_json::json!({"data":{"models":[{"slug":"a"}]}});
        assert_eq!(parse_models(&v).len(), 1);
    }

    #[test]
    fn 空响应不报错() {
        assert!(parse_models(&serde_json::json!({})).is_empty());
        assert!(parse_models(&serde_json::json!({"data":{"models":[]}})).is_empty());
    }
}
