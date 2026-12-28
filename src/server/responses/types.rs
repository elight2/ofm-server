//! OpenAI Responses API 线格式类型（仅覆盖本服务器需要转发的子集）。
//!
//! 设计原则与 chat 侧一致：
//! * 请求侧尽可能宽松（未知顶层字段忽略；明显不支持的字段/工具/输入项在
//!   转换层明确拒绝，见 [`super::request`]）；
//! * 响应侧严格，保证下游 OpenAI 客户端能解析。
//!
//! 参考实现形态来自实测网关 `api.beichenapi.com`（一个实现了 Responses 的
//! 第三方网关）：`output` 项带 `status`、`content` 里带 `annotations`/
//! `logprobs`、`reasoning` 用 `summary` 系列事件、SSE 末尾发 `data: [DONE]`。
//! 字段取舍（是否发某些可选字段）见 README 与实现注释。

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------- 请求

/// `POST /v1/responses` 请求体。
///
/// 只解析我们真正支持的字段；其余顶层字段（`temperature`、`top_p`、
/// `max_output_tokens`、`reasoning`、`store`、`metadata`、`parallel_tool_calls`、
/// `truncation`、`include`、`stream_options` 等）一律忽略——它们要么交给供应商
/// 层自行丢弃（`reasoning` 等，见 `provider-info/trae.md` §0），要么本服务器
/// 无状态根本无法实现（`store`/`previous_response_id`）。
#[derive(Debug, Clone, Deserialize)]
pub struct ResponseRequest {
    /// `供应商id/模型名`。
    pub model: String,
    /// 字符串（等价于一条 user 消息）或输入项数组。
    #[serde(default)]
    pub input: Option<Input>,
    /// 系统提示词，等价于在消息最前面放一条 system 消息。
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub stream: bool,
    #[serde(default)]
    pub tools: Option<Vec<Tool>>,
    #[serde(default)]
    pub tool_choice: Option<Value>,
    /// 续轮引用：本服务器无状态，明确拒绝（见转换层）。
    #[serde(default)]
    pub previous_response_id: Option<String>,
    /// 其余字段本服务器不转发，忽略。
    #[serde(flatten)]
    #[allow(dead_code)]
    pub extra: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Input {
    Text(String),
    Items(Vec<InputItem>),
}

/// 输入项。用 `Value` 承接再按 `type` 分派，便于把「不支持的 item 类型」
/// 变成明确错误而不是反序列化报错。
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum InputItem {
    /// 便于对未知类型给出可读错误。注意 `serde(untagged)` 按声明顺序尝试，
    /// 因此先试已知的映射形态，最后兜底。
    Message(ItemMessage),
    FunctionCall(ItemFunctionCall),
    FunctionCallOutput(ItemFunctionCallOutput),
    Other(#[allow(dead_code)] Value),
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemMessage {
    pub role: String,
    #[serde(default)]
    pub content: Option<MessageContent>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum MessageContent {
    Text(String),
    Parts(Vec<ContentPart>),
}

/// 输入内容片段。`input_text` 与 `output_text` 都映射为文本；
/// `input_image.image_url` 是**字符串**（`data:` URL 或 http URL），
/// 不是 chat 那种嵌套 `{url}` 对象。
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type")]
pub enum ContentPart {
    #[serde(rename = "input_text")]
    InputText { text: String },
    #[serde(rename = "output_text")]
    OutputText { text: String },
    #[serde(rename = "input_image")]
    InputImage {
        image_url: String,
        #[serde(default)]
        detail: Option<String>,
    },
    #[serde(rename = "input_file")]
    InputFile {
        #[serde(default)]
        #[allow(dead_code)]
        file_id: Option<String>,
        #[serde(default)]
        #[allow(dead_code)]
        file_url: Option<String>,
        #[serde(default)]
        #[allow(dead_code)]
        file_data: Option<String>,
        #[serde(default)]
        #[allow(dead_code)]
        filename: Option<String>,
    },
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemFunctionCall {
    #[serde(rename = "type")]
    #[allow(dead_code)]
    pub kind: String,
    pub call_id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ItemFunctionCallOutput {
    #[serde(rename = "type")]
    #[allow(dead_code)]
    pub kind: String,
    pub call_id: String,
    pub output: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Tool {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub parameters: Option<Value>,
    /// 其余字段（`strict` 等）忽略。
    #[serde(flatten)]
    #[allow(dead_code)]
    pub extra: serde_json::Map<String, Value>,
}

// ---------------------------------------------------------------- 响应（非流式）

#[derive(Debug, Clone, Serialize)]
pub struct ResponseObject {
    pub id: String,
    pub object: &'static str,
    pub created_at: u64,
    pub model: String,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ResponseError>,
    pub output: Vec<OutputItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<ResponseUsage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub incomplete_details: Option<IncompleteDetails>,
}

/// 失败时 `status` 为 `failed`、`error` 非空。
#[derive(Debug, Clone, Serialize)]
pub struct ResponseError {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct IncompleteDetails {
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum OutputItem {
    #[serde(rename = "message")]
    Message {
        id: String,
        status: &'static str,
        role: &'static str,
        content: Vec<OutputText>,
    },
    #[serde(rename = "function_call")]
    FunctionCall {
        id: String,
        status: &'static str,
        call_id: String,
        name: String,
        arguments: String,
    },
    #[serde(rename = "reasoning")]
    Reasoning {
        id: String,
        summary: Vec<SummaryText>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputText {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub text: String,
    pub annotations: Vec<Value>,
    pub logprobs: Vec<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SummaryText {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ResponseUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens_details: Option<InputTokensDetails>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens_details: Option<OutputTokensDetails>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct InputTokensDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct OutputTokensDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
}

// ---------------------------------------------------------------- 响应（流式）

/// 一条流式事件。
///
/// 官方每个事件都带 `type` 字段；SSE 里同时写 `event: <type>` 行与
/// `data: {json}` 行（与实测网关一致）。
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum StreamEvent {
    #[serde(rename = "response.created")]
    Created {
        response: ResponseObject,
        sequence_number: u64,
    },
    #[serde(rename = "response.in_progress")]
    InProgress {
        response: ResponseObject,
        sequence_number: u64,
    },
    #[serde(rename = "response.output_item.added")]
    OutputItemAdded {
        item: OutputItem,
        output_index: usize,
        sequence_number: u64,
    },
    #[serde(rename = "response.content_part.added")]
    ContentPartAdded {
        item_id: String,
        output_index: usize,
        content_index: usize,
        part: OutputText,
        sequence_number: u64,
    },
    #[serde(rename = "response.output_text.delta")]
    OutputTextDelta {
        item_id: String,
        output_index: usize,
        content_index: usize,
        delta: String,
        sequence_number: u64,
    },
    #[serde(rename = "response.output_text.done")]
    OutputTextDone {
        item_id: String,
        output_index: usize,
        content_index: usize,
        text: String,
        sequence_number: u64,
    },
    #[serde(rename = "response.content_part.done")]
    ContentPartDone {
        item_id: String,
        output_index: usize,
        content_index: usize,
        part: OutputText,
        sequence_number: u64,
    },
    #[serde(rename = "response.output_item.done")]
    OutputItemDone {
        item: OutputItem,
        output_index: usize,
        sequence_number: u64,
    },
    #[serde(rename = "response.reasoning_summary_part.added")]
    ReasoningSummaryPartAdded {
        item_id: String,
        output_index: usize,
        summary_index: usize,
        part: SummaryText,
        sequence_number: u64,
    },
    #[serde(rename = "response.reasoning_summary_text.delta")]
    ReasoningSummaryTextDelta {
        item_id: String,
        output_index: usize,
        summary_index: usize,
        delta: String,
        sequence_number: u64,
    },
    #[serde(rename = "response.reasoning_summary_text.done")]
    ReasoningSummaryTextDone {
        item_id: String,
        output_index: usize,
        summary_index: usize,
        text: String,
        sequence_number: u64,
    },
    #[serde(rename = "response.reasoning_summary_part.done")]
    ReasoningSummaryPartDone {
        item_id: String,
        output_index: usize,
        summary_index: usize,
        part: SummaryText,
        sequence_number: u64,
    },
    #[serde(rename = "response.function_call_arguments.delta")]
    FunctionCallArgumentsDelta {
        item_id: String,
        output_index: usize,
        call_id: String,
        name: String,
        delta: String,
        sequence_number: u64,
    },
    #[serde(rename = "response.function_call_arguments.done")]
    FunctionCallArgumentsDone {
        item_id: String,
        output_index: usize,
        call_id: String,
        name: String,
        arguments: String,
        sequence_number: u64,
    },
    #[serde(rename = "response.completed")]
    Completed {
        response: ResponseObject,
        sequence_number: u64,
    },
    #[serde(rename = "response.failed")]
    Failed {
        response: ResponseObject,
        sequence_number: u64,
    },
    #[serde(rename = "response.incomplete")]
    Incomplete {
        response: ResponseObject,
        sequence_number: u64,
    },
}

impl StreamEvent {
    /// `type` 取值，用于 SSE 的 `event:` 行。
    pub fn event_name(&self) -> &'static str {
        match self {
            StreamEvent::Created { .. } => "response.created",
            StreamEvent::InProgress { .. } => "response.in_progress",
            StreamEvent::OutputItemAdded { .. } => "response.output_item.added",
            StreamEvent::ContentPartAdded { .. } => "response.content_part.added",
            StreamEvent::OutputTextDelta { .. } => "response.output_text.delta",
            StreamEvent::OutputTextDone { .. } => "response.output_text.done",
            StreamEvent::ContentPartDone { .. } => "response.content_part.done",
            StreamEvent::OutputItemDone { .. } => "response.output_item.done",
            StreamEvent::ReasoningSummaryPartAdded { .. } => {
                "response.reasoning_summary_part.added"
            }
            StreamEvent::ReasoningSummaryTextDelta { .. } => {
                "response.reasoning_summary_text.delta"
            }
            StreamEvent::ReasoningSummaryTextDone { .. } => "response.reasoning_summary_text.done",
            StreamEvent::ReasoningSummaryPartDone { .. } => "response.reasoning_summary_part.done",
            StreamEvent::FunctionCallArgumentsDelta { .. } => {
                "response.function_call_arguments.delta"
            }
            StreamEvent::FunctionCallArgumentsDone { .. } => {
                "response.function_call_arguments.done"
            }
            StreamEvent::Completed { .. } => "response.completed",
            StreamEvent::Failed { .. } => "response.failed",
            StreamEvent::Incomplete { .. } => "response.incomplete",
        }
    }
}

// ---------------------------------------------------------------- 错误

/// 与 chat 侧同形的 OpenAI 错误体（下游统一格式）。
#[derive(Debug, Clone, Serialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, Serialize)]
pub struct ErrorDetail {
    pub message: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub param: Option<String>,
    pub code: Option<String>,
}

// ---------------------------------------------------------------- 输入 token 估算

/// `POST /v1/responses/input_tokens` 的响应。
///
/// 当前不提供该端点（见模块注释），保留类型定义以便后续实现。
#[allow(dead_code)]
#[derive(Debug, Clone, Serialize)]
pub struct InputTokensResponse {
    pub object: &'static str,
    pub input_tokens: u64,
}
