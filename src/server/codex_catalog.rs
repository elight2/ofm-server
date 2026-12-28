//! Codex CLI 的模型目录（`GET /v1/models?client_version=<ver>`）。
//!
//! OpenAI 标准 `/v1/models` 返回 `{"object":"list","data":[{"id":...}]}`；
//! 而 Codex CLI 的 `ModelsClient` 只认 `{"models":[ModelInfo...]}` 形态
//! （`codex-api/src/endpoint/models.rs`，字段定义 `codex-protocol` 的
//! `ModelInfo`），且它请求时必然附加 `?client_version=<版本>`。
//!
//! 参考实现（实测 `api.beichenapi.com`）：**同一端点按 `client_version` 分流**——
//! 带了非空值就返回 Codex 形态，否则返回 OpenAI 标准形态，因此对 chat 客户端零影响。
//!
//! 这里只下发 Codex 解析所需的字段（必填项 + 少量可选），其余可选字段由
//! `serde(default)` / `Option` 兜底。`model_messages.instructions_template`
//! 不下发的话 Codex 会拒绝解析（缺 `base_instructions` 又缺模板），
//! 且空模板等于没有系统提示词——故使用 Codex 自带的默认提示词
//! （`codex-rs/models-manager/prompt.md`，与无目录条目时的兜底行为一致）。

use serde::Serialize;

/// Codex 默认系统提示词（来自 codex-rs `models-manager/prompt.md`）。
///
/// 当模型不在 Codex 内置目录里时，Codex 自己会用这份提示词作为兜底
/// （`model_info_from_slug` → `local_model_messages()`），这里保持一致。
const CODEX_PROMPT: &str = include_str!("codex_catalog_prompt.md");

/// `GET /v1/models?client_version=...` 的响应体。
#[derive(Debug, Clone, Serialize)]
pub struct CodexModelsResponse {
    pub models: Vec<CodexModelInfo>,
}

/// Codex `ModelInfo` 的最小子集（见 `codex-rs/protocol/src/openai_models.rs`）。
#[derive(Debug, Clone, Serialize)]
pub struct CodexModelInfo {
    pub slug: String,
    pub display_name: String,
    pub description: Option<String>,
    pub default_reasoning_level: Option<String>,
    pub supported_reasoning_levels: Vec<ReasoningEffortPreset>,
    pub shell_type: &'static str,
    pub visibility: &'static str,
    pub supported_in_api: bool,
    pub priority: i32,
    pub additional_speed_tiers: Vec<String>,
    pub service_tiers: Vec<String>,
    pub default_service_tier: Option<String>,
    pub availability_nux: Option<String>,
    pub upgrade: Option<String>,
    pub model_messages: ModelMessages,
    pub support_verbosity: bool,
    pub default_verbosity: Option<String>,
    pub apply_patch_tool_type: Option<String>,
    pub web_search_tool_type: &'static str,
    pub truncation_policy: TruncationPolicy,
    pub supports_image_detail_original: bool,
    pub effective_context_window_percent: i64,
    pub experimental_supported_tools: Vec<String>,
    pub input_modalities: Vec<&'static str>,
    pub supports_search_tool: bool,
    pub include_apps_usage_instructions: bool,
    pub include_plugin_usage_instructions: bool,
    pub include_skills_usage_instructions: bool,
    pub supports_reasoning_summary_parameter: bool,
    pub default_reasoning_summary: &'static str,
    pub deferred_message_user_tools: bool,
    pub defer_environment_context: bool,
    pub supports_experimental_context: bool,
    pub use_responses_lite: bool,
    pub supports_reasoning_effort_updates: bool,
    pub node_repl_auto_review_required: bool,
    pub node_repl_disabled: bool,
}

/// Codex `ModelMessages` 里我们下发的那部分（只给 `instructions_template`）。
#[derive(Debug, Clone, Serialize)]
pub struct ModelMessages {
    pub instructions_template: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReasoningEffortPreset {
    pub effort: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct TruncationPolicy {
    pub mode: &'static str,
    pub limit: i64,
}

impl CodexModelInfo {
    /// 单个模型的目录条目：必填字段 + Codex 的默认提示词。
    ///
    /// `display_name` 与 `slug` 同用 `供应商id/模型名`：Codex 的选择器显示
    /// 的是 `display_name`，而下发给上游的模型 id 是 `slug`，两者一致才好看
    /// 出对应供应商；不用上游给的展示名。
    pub fn new(slug: String) -> Self {
        Self {
            display_name: slug.clone(),
            slug,
            description: None,
            default_reasoning_level: None,
            supported_reasoning_levels: Vec::new(),
            shell_type: "unified_exec",
            visibility: "list",
            supported_in_api: true,
            priority: 99,
            additional_speed_tiers: Vec::new(),
            service_tiers: Vec::new(),
            default_service_tier: None,
            availability_nux: None,
            upgrade: None,
            model_messages: ModelMessages {
                instructions_template: CODEX_PROMPT,
            },
            support_verbosity: false,
            default_verbosity: None,
            apply_patch_tool_type: None,
            web_search_tool_type: "text",
            truncation_policy: TruncationPolicy {
                mode: "bytes",
                limit: 10_000,
            },
            supports_image_detail_original: false,
            effective_context_window_percent: 95,
            experimental_supported_tools: Vec::new(),
            input_modalities: vec!["text", "image"],
            supports_search_tool: false,
            include_apps_usage_instructions: false,
            include_plugin_usage_instructions: false,
            include_skills_usage_instructions: false,
            supports_reasoning_summary_parameter: true,
            default_reasoning_summary: "auto",
            deferred_message_user_tools: false,
            defer_environment_context: false,
            supports_experimental_context: false,
            use_responses_lite: false,
            supports_reasoning_effort_updates: false,
            node_repl_auto_review_required: false,
            node_repl_disabled: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CodexModelInfo;

    #[test]
    fn 序列化含_codex_必填字段() {
        let m = CodexModelInfo::new("trae/glm-5.2".into());
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["slug"], "trae/glm-5.2");
        assert_eq!(v["display_name"], "trae/glm-5.2");
        assert_eq!(v["shell_type"], "unified_exec");
        assert_eq!(v["visibility"], "list");
        assert_eq!(v["supported_in_api"], true);
        assert!(v["priority"].is_i64());
        assert!(v["truncation_policy"]["mode"].is_string());
        assert!(v["truncation_policy"]["limit"].is_i64());
        assert!(v["experimental_supported_tools"].is_array());
        assert!(v["model_messages"]["instructions_template"].is_string());
        assert!(
            !v["model_messages"]["instructions_template"]
                .as_str()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn 展示名也是供应商加模型名() {
        let m = CodexModelInfo::new("trae/glm-5.2".into());
        assert_eq!(m.display_name, "trae/glm-5.2");
        assert_eq!(m.slug, "trae/glm-5.2");
    }
}
