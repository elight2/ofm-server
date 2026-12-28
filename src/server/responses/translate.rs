//! 内部事件流 → OpenAI Responses 线格式。
//!
//! 负责两件事：
//! 1. 流式：逐事件转 SSE 帧（`event: response.*` + `data: {json}`）；
//! 2. 非流式：聚合全部事件为单个 `response` 对象。
//!
//! 事件序列对齐实测网关（`api.beichenapi.com`）：
//! * 文本：`created` → `in_progress` → `output_item.added` →
//!   `content_part.added` → `output_text.delta`×N → `output_text.done` →
//!   `content_part.done` → `output_item.done` → `completed`；
//! * 推理：`output_item.added`(reasoning) → `reasoning_summary_part.added` →
//!   `reasoning_summary_text.delta`×N → `reasoning_summary_text.done` →
//!   `reasoning_summary_part.done` → `output_item.done`；
//! * 工具调用：`output_item.added`(function_call) →
//!   `function_call_arguments.delta` → `function_call_arguments.done` →
//!   `output_item.done`；
//! * 失败：`response.failed`（带 `error`）；中途截断：`response.incomplete`。
//!
//! 与 chat 侧一致的错误策略：错误出现在任何内容之前且由调用方以 HTTP 错误码
//! 表达；一旦已有内容，则以流内 `response.failed` 收尾。

use std::collections::BTreeMap;

use bytes::Bytes;
use futures_util::StreamExt;

use crate::core::events::{self as ev, ErrorKind, Event, FinishReason};
use crate::core::provider::ProviderError;

use super::types as wire;

/// `response` 对象的 id：`resp_` + 32 位 hex。
pub fn gen_response_id() -> String {
    format!("resp_{}", crate::core::text::uuid_v4_simple())
}

/// 输出项 id（`msg_`/`fc_`/`rs_` 前缀 + 12 字节随机 hex）。
pub fn gen_item_id(prefix: &str) -> String {
    let mut buf = [0u8; 12];
    let _ = getrandom::fill(&mut buf);
    format!("{prefix}_{}", crate::core::text::hex_lower(&buf))
}

/// 流式/非流式共用的输出上下文。
pub struct Ctx {
    pub response_id: String,
    pub created_at: u64,
    pub model: String,
}

/// usage 是否含有有效信息。
fn has_usage(u: &ev::Usage) -> bool {
    u.prompt_tokens > 0 || u.completion_tokens > 0 || u.total_tokens > 0
}

fn to_wire_usage(u: &ev::Usage) -> wire::ResponseUsage {
    wire::ResponseUsage {
        input_tokens: u.prompt_tokens,
        output_tokens: u.completion_tokens,
        total_tokens: u.total_tokens,
        input_tokens_details: u.cached_tokens.map(|c| wire::InputTokensDetails {
            cached_tokens: Some(c),
        }),
        output_tokens_details: u.reasoning_tokens.map(|r| wire::OutputTokensDetails {
            reasoning_tokens: Some(r),
        }),
    }
}

/// 把 `ErrorKind` 映射为下游错误体里的 `type` 字符串。
fn error_kind_name(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Authentication => "authentication_error",
        ErrorKind::InvalidRequest => "invalid_request_error",
        ErrorKind::RateLimit => "rate_limit_error",
        ErrorKind::Api => "api_error",
    }
}

/// 首帧为错误时，返回 HTTP 状态码与错误体（此时尚未发出任何内容）。
pub fn classify_first(event: &ev::Event) -> Option<(u16, wire::ErrorBody)> {
    match event {
        Event::Error(e) => {
            let status = match e.kind {
                ErrorKind::Authentication => 401,
                ErrorKind::InvalidRequest => 400,
                ErrorKind::RateLimit => 429,
                ErrorKind::Api => 502,
            };
            Some((
                status,
                wire::ErrorBody {
                    error: wire::ErrorDetail {
                        message: e.message.clone(),
                        kind: error_kind_name(e.kind).to_string(),
                        param: None,
                        code: e.code.clone(),
                    },
                },
            ))
        }
        _ => None,
    }
}

/// 供应商整体失败（未进入事件流）时构造错误体。
pub fn provider_err_body(e: &ProviderError) -> wire::ErrorBody {
    let kind = match e {
        ProviderError::NotLoggedIn(_) | ProviderError::Unauthorized(_) => "authentication_error",
        ProviderError::RateLimit(_) => "rate_limit_error",
        _ => "api_error",
    };
    wire::ErrorBody {
        error: wire::ErrorDetail {
            message: e.to_string(),
            kind: kind.to_string(),
            param: None,
            code: None,
        },
    }
}

/// 供应商整体失败对应的 HTTP 状态码。
pub fn provider_err_status(e: &ProviderError) -> u16 {
    match e {
        ProviderError::NotLoggedIn(_) | ProviderError::Unauthorized(_) => 401,
        ProviderError::RateLimit(_) => 429,
        _ => 502,
    }
}

/// 由 `error.type` 反查 HTTP 状态码（非流式聚合失败）。
pub fn status_for_error_type(kind: &str) -> axum::http::StatusCode {
    use axum::http::StatusCode;
    match kind {
        "authentication_error" => StatusCode::UNAUTHORIZED,
        "invalid_request_error" => StatusCode::BAD_REQUEST,
        "rate_limit_error" => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::BAD_GATEWAY,
    }
}

/// `FinishReason` → response 的 `incomplete_details.reason`。
fn incomplete_reason(f: FinishReason) -> Option<&'static str> {
    match f {
        FinishReason::Length => Some("max_output_tokens"),
        FinishReason::ContentFilter => Some("content_filter"),
        _ => None,
    }
}

/// 由 `FinishReason` 决定 response 的 `status`。
fn final_status(f: FinishReason) -> &'static str {
    if incomplete_reason(f).is_some() {
        "incomplete"
    } else {
        "completed"
    }
}

/// 把「首个事件」和「余下流」重新拼成一个流。
fn rejoin(first: Option<Event>, rest: ev::EventStream) -> ev::EventStream {
    let head = futures_util::stream::iter(first);
    Box::pin(head.chain(rest))
}

// ---------------------------------------------------------------- 非流式聚合

/// 非流式聚合：把全部事件折叠成一个 `response` 对象。
pub async fn aggregate(
    ctx: Ctx,
    first: Option<Event>,
    rest: ev::EventStream,
) -> Result<wire::ResponseObject, wire::ErrorBody> {
    let mut text = String::new();
    let mut reasoning = String::new();
    // 工具调用：index → (id, name, arguments)
    let mut tool_calls: BTreeMap<u32, (String, String, String)> = BTreeMap::new();
    let mut usage: Option<wire::ResponseUsage> = None;
    let mut finish = FinishReason::Stop;

    let all = rejoin(first, rest);
    futures_util::pin_mut!(all);
    while let Some(event) = all.next().await {
        match event {
            Event::Text(t) => text.push_str(&t),
            Event::Reasoning(r) => reasoning.push_str(&r),
            Event::ToolCall(tc) => {
                let entry = tool_calls
                    .entry(tc.index)
                    .or_insert_with(|| (String::new(), String::new(), String::new()));
                if let Some(id) = tc.id.filter(|s| !s.is_empty()) {
                    entry.0 = id;
                }
                if let Some(name) = tc.name.filter(|s| !s.is_empty()) {
                    entry.1 = name;
                }
                if let Some(args) = tc.arguments {
                    entry.2.push_str(&args);
                }
            }
            Event::Usage(u) => {
                if has_usage(&u) || usage.is_none() {
                    usage = Some(to_wire_usage(&u));
                }
            }
            Event::Finish(f) => finish = f,
            Event::Error(e) => {
                return Err(wire::ErrorBody {
                    error: wire::ErrorDetail {
                        message: e.message,
                        kind: error_kind_name(e.kind).to_string(),
                        param: None,
                        code: e.code,
                    },
                });
            }
        }
    }

    let saw_tool = !tool_calls.is_empty();

    let mut output = Vec::new();
    if !reasoning.is_empty() {
        output.push(wire::OutputItem::Reasoning {
            id: gen_item_id("rs"),
            summary: vec![wire::SummaryText {
                kind: "summary_text",
                text: reasoning,
            }],
        });
    }
    // 与 chat 侧一致：有工具调用且没有正文时，不发空文本消息项。
    if !text.is_empty() || !saw_tool {
        output.push(wire::OutputItem::Message {
            id: gen_item_id("msg"),
            status: "completed",
            role: "assistant",
            content: vec![wire::OutputText {
                kind: "output_text",
                text,
                annotations: vec![],
                logprobs: vec![],
            }],
        });
    }
    for (id, name, arguments) in tool_calls.into_values() {
        output.push(wire::OutputItem::FunctionCall {
            id: gen_item_id("fc"),
            status: "completed",
            call_id: if id.is_empty() {
                format!("call_{}", crate::core::text::uuid_v4_simple())
            } else {
                id
            },
            name,
            arguments,
        });
    }

    let status = final_status(finish);
    let incomplete_details = if status == "incomplete" {
        incomplete_reason(finish).map(|r| wire::IncompleteDetails {
            reason: r.to_string(),
        })
    } else {
        None
    };

    Ok(wire::ResponseObject {
        id: ctx.response_id,
        object: "response",
        created_at: ctx.created_at,
        model: ctx.model,
        status,
        error: None,
        output,
        usage,
        incomplete_details,
    })
}

// ---------------------------------------------------------------- 流式

/// 已启动但尚未 `done` 的输出项。
enum OpenItem {
    Reasoning {
        id: String,
        output_index: usize,
        text: String,
    },
    Message {
        id: String,
        output_index: usize,
        text: String,
    },
    FunctionCall {
        id: String,
        output_index: usize,
        call_id: String,
        name: String,
        arguments: String,
        /// 上游 `index`，用于判断续帧复用同一个项。
        upstream_index: u32,
    },
}

impl OpenItem {
    fn output_index(&self) -> usize {
        match self {
            OpenItem::Reasoning { output_index, .. }
            | OpenItem::Message { output_index, .. }
            | OpenItem::FunctionCall { output_index, .. } => *output_index,
        }
    }

    fn into_output_item(self) -> wire::OutputItem {
        match self {
            OpenItem::Reasoning { id, text, .. } => wire::OutputItem::Reasoning {
                id,
                summary: vec![wire::SummaryText {
                    kind: "summary_text",
                    text,
                }],
            },
            OpenItem::Message { id, text, .. } => wire::OutputItem::Message {
                id,
                status: "completed",
                role: "assistant",
                content: vec![wire::OutputText {
                    kind: "output_text",
                    text,
                    annotations: vec![],
                    logprobs: vec![],
                }],
            },
            OpenItem::FunctionCall {
                id,
                call_id,
                name,
                arguments,
                ..
            } => wire::OutputItem::FunctionCall {
                id,
                status: "completed",
                call_id,
                name,
                arguments,
            },
        }
    }
}

/// 流式状态机。
struct StreamState {
    ctx: Ctx,
    seq: u64,
    /// 已完成的输出项（按 output_index 升序）。
    done_items: Vec<wire::OutputItem>,
    /// 当前未结束的输出项（最多一个：内容流里同一时刻只有一种活动输出）。
    open: Option<OpenItem>,
    /// 下一个 `output_index`。
    next_index: usize,
    usage: Option<wire::ResponseUsage>,
    finish: FinishReason,
    /// 已发终态事件（`completed`/`incomplete`/`failed`），之后只放行 usage。
    terminal: bool,
    /// `response.created` 是否已经发过（首帧触发）。
    started: bool,
}

impl StreamState {
    fn new(ctx: Ctx) -> Self {
        Self {
            ctx,
            seq: 0,
            done_items: Vec::new(),
            open: None,
            next_index: 0,
            usage: None,
            finish: FinishReason::Stop,
            terminal: false,
            started: false,
        }
    }

    fn seq(&mut self) -> u64 {
        let n = self.seq;
        self.seq += 1;
        n
    }

    /// 首帧前补发 `response.created` 与 `response.in_progress`。
    fn emit_start(&mut self, out: &mut Vec<wire::StreamEvent>) {
        if self.started {
            return;
        }
        self.started = true;
        let base = wire::ResponseObject {
            id: self.ctx.response_id.clone(),
            object: "response",
            created_at: self.ctx.created_at,
            model: self.ctx.model.clone(),
            status: "in_progress",
            error: None,
            output: vec![],
            usage: None,
            incomplete_details: None,
        };
        let seq = self.seq();
        out.push(wire::StreamEvent::Created {
            response: base.clone(),
            sequence_number: seq,
        });
        let seq = self.seq();
        out.push(wire::StreamEvent::InProgress {
            response: base,
            sequence_number: seq,
        });
    }

    /// 结束当前打开的输出项，发出对应的 done 系列。
    fn close_open(&mut self, out: &mut Vec<wire::StreamEvent>) {
        let Some(item) = self.open.take() else {
            return;
        };
        match &item {
            OpenItem::Reasoning {
                id,
                output_index,
                text,
            } => {
                let seq = self.seq();
                out.push(wire::StreamEvent::ReasoningSummaryTextDone {
                    item_id: id.clone(),
                    output_index: *output_index,
                    summary_index: 0,
                    text: text.clone(),
                    sequence_number: seq,
                });
                let seq = self.seq();
                out.push(wire::StreamEvent::ReasoningSummaryPartDone {
                    item_id: id.clone(),
                    output_index: *output_index,
                    summary_index: 0,
                    part: wire::SummaryText {
                        kind: "summary_text",
                        text: text.clone(),
                    },
                    sequence_number: seq,
                });
            }
            OpenItem::Message {
                id,
                output_index,
                text,
            } => {
                let seq = self.seq();
                out.push(wire::StreamEvent::OutputTextDone {
                    item_id: id.clone(),
                    output_index: *output_index,
                    content_index: 0,
                    text: text.clone(),
                    sequence_number: seq,
                });
                let seq = self.seq();
                out.push(wire::StreamEvent::ContentPartDone {
                    item_id: id.clone(),
                    output_index: *output_index,
                    content_index: 0,
                    part: wire::OutputText {
                        kind: "output_text",
                        text: text.clone(),
                        annotations: vec![],
                        logprobs: vec![],
                    },
                    sequence_number: seq,
                });
            }
            OpenItem::FunctionCall {
                id,
                output_index,
                call_id,
                name,
                arguments,
                ..
            } => {
                let seq = self.seq();
                out.push(wire::StreamEvent::FunctionCallArgumentsDone {
                    item_id: id.clone(),
                    output_index: *output_index,
                    call_id: call_id.clone(),
                    name: name.clone(),
                    arguments: arguments.clone(),
                    sequence_number: seq,
                });
            }
        }
        // 共同收尾：item.done，并把该项记入已完成列表。
        let output_index = item.output_index();
        let item_out = item.into_output_item();
        let seq = self.seq();
        out.push(wire::StreamEvent::OutputItemDone {
            item: item_out.clone(),
            output_index,
            sequence_number: seq,
        });
        self.done_items.push(item_out);
    }

    /// 结束所有打开项并构造最终 `response` 对象。
    fn finish_with(
        &mut self,
        out: &mut Vec<wire::StreamEvent>,
        status: &'static str,
        error: Option<wire::ResponseError>,
    ) -> wire::ResponseObject {
        self.close_open(out);
        let incomplete_details = if status == "incomplete" {
            incomplete_reason(self.finish).map(|r| wire::IncompleteDetails {
                reason: r.to_string(),
            })
        } else {
            None
        };
        wire::ResponseObject {
            id: self.ctx.response_id.clone(),
            object: "response",
            created_at: self.ctx.created_at,
            model: self.ctx.model.clone(),
            status,
            error,
            output: self.done_items.clone(),
            usage: self.usage.clone(),
            incomplete_details,
        }
    }

    fn map(&mut self, event: Event) -> Vec<wire::StreamEvent> {
        let mut out = Vec::new();
        if self.terminal {
            // 终态之后只放行 usage（codearts 把 usage 放在 finish 之后）。
            if let Event::Usage(u) = event
                && has_usage(&u)
            {
                self.usage = Some(to_wire_usage(&u));
            }
            return out;
        }
        self.emit_start(&mut out);
        match event {
            Event::Text(t) => {
                if t.is_empty() {
                    return out;
                }
                // 非文本项打开时：先结束它。
                if !matches!(self.open, Some(OpenItem::Message { .. })) {
                    self.close_open(&mut out);
                    let idx = self.next_index;
                    self.next_index += 1;
                    let id = gen_item_id("msg");
                    let seq = self.seq();
                    out.push(wire::StreamEvent::OutputItemAdded {
                        item: wire::OutputItem::Message {
                            id: id.clone(),
                            status: "in_progress",
                            role: "assistant",
                            content: vec![wire::OutputText {
                                kind: "output_text",
                                text: String::new(),
                                annotations: vec![],
                                logprobs: vec![],
                            }],
                        },
                        output_index: idx,
                        sequence_number: seq,
                    });
                    let seq = self.seq();
                    out.push(wire::StreamEvent::ContentPartAdded {
                        item_id: id.clone(),
                        output_index: idx,
                        content_index: 0,
                        part: wire::OutputText {
                            kind: "output_text",
                            text: String::new(),
                            annotations: vec![],
                            logprobs: vec![],
                        },
                        sequence_number: seq,
                    });
                    self.open = Some(OpenItem::Message {
                        id,
                        output_index: idx,
                        text: String::new(),
                    });
                }
                let seq = self.seq();
                if let Some(OpenItem::Message {
                    id,
                    output_index,
                    text,
                }) = &mut self.open
                {
                    text.push_str(&t);
                    out.push(wire::StreamEvent::OutputTextDelta {
                        item_id: id.clone(),
                        output_index: *output_index,
                        content_index: 0,
                        delta: t,
                        sequence_number: seq,
                    });
                }
            }
            Event::Reasoning(r) => {
                if r.is_empty() {
                    return out;
                }
                if !matches!(self.open, Some(OpenItem::Reasoning { .. })) {
                    // 推理只能在最前面（文本/工具已出现时忽略迟到的推理增量）。
                    if self.open.is_some() || !self.done_items.is_empty() {
                        return out;
                    }
                    let idx = self.next_index;
                    self.next_index += 1;
                    let id = gen_item_id("rs");
                    let seq = self.seq();
                    out.push(wire::StreamEvent::OutputItemAdded {
                        item: wire::OutputItem::Reasoning {
                            id: id.clone(),
                            summary: vec![],
                        },
                        output_index: idx,
                        sequence_number: seq,
                    });
                    let seq = self.seq();
                    out.push(wire::StreamEvent::ReasoningSummaryPartAdded {
                        item_id: id.clone(),
                        output_index: idx,
                        summary_index: 0,
                        part: wire::SummaryText {
                            kind: "summary_text",
                            text: String::new(),
                        },
                        sequence_number: seq,
                    });
                    self.open = Some(OpenItem::Reasoning {
                        id,
                        output_index: idx,
                        text: String::new(),
                    });
                }
                let seq = self.seq();
                if let Some(OpenItem::Reasoning {
                    id,
                    output_index,
                    text,
                }) = &mut self.open
                {
                    text.push_str(&r);
                    out.push(wire::StreamEvent::ReasoningSummaryTextDelta {
                        item_id: id.clone(),
                        output_index: *output_index,
                        summary_index: 0,
                        delta: r,
                        sequence_number: seq,
                    });
                }
            }
            Event::ToolCall(tc) => {
                // 同一个 index 续帧时沿用已打开的项；否则结束旧项、新开一项。
                let reuse = matches!(
                    &self.open,
                    Some(OpenItem::FunctionCall { upstream_index, .. })
                        if *upstream_index == tc.index
                );
                if !reuse {
                    self.close_open(&mut out);
                    let idx = self.next_index;
                    self.next_index += 1;
                    let item_id = gen_item_id("fc");
                    let call_id =
                        tc.id.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| {
                            format!("call_{}", crate::core::text::uuid_v4_simple())
                        });
                    let name = tc
                        .name
                        .clone()
                        .filter(|s| !s.is_empty())
                        .unwrap_or_default();
                    let seq = self.seq();
                    out.push(wire::StreamEvent::OutputItemAdded {
                        item: wire::OutputItem::FunctionCall {
                            id: item_id.clone(),
                            status: "in_progress",
                            call_id: call_id.clone(),
                            name: name.clone(),
                            arguments: String::new(),
                        },
                        output_index: idx,
                        sequence_number: seq,
                    });
                    self.open = Some(OpenItem::FunctionCall {
                        id: item_id,
                        output_index: idx,
                        call_id,
                        name,
                        arguments: String::new(),
                        upstream_index: tc.index,
                    });
                }
                // 续帧里可能补名字/补参数。
                if let Some(OpenItem::FunctionCall {
                    id,
                    output_index,
                    call_id,
                    name,
                    arguments,
                    ..
                }) = &mut self.open
                {
                    if name.is_empty()
                        && let Some(n) = tc.name.filter(|s| !s.is_empty())
                    {
                        *name = n;
                    }
                    let args = tc.arguments.unwrap_or_default();
                    if !args.is_empty() {
                        arguments.push_str(&args);
                        let id = id.clone();
                        let call_id = call_id.clone();
                        let name = name.clone();
                        let output_index = *output_index;
                        let seq = self.seq();
                        out.push(wire::StreamEvent::FunctionCallArgumentsDelta {
                            item_id: id,
                            output_index,
                            call_id,
                            name,
                            delta: args,
                            sequence_number: seq,
                        });
                    }
                }
            }
            Event::Usage(u) => {
                if has_usage(&u) {
                    self.usage = Some(to_wire_usage(&u));
                }
            }
            Event::Finish(reason) => {
                self.finish = reason;
                self.terminal = true;
                let status = final_status(reason);
                let resp = self.finish_with(&mut out, status, None);
                let seq = self.seq();
                if status == "incomplete" {
                    out.push(wire::StreamEvent::Incomplete {
                        response: resp,
                        sequence_number: seq,
                    });
                } else {
                    out.push(wire::StreamEvent::Completed {
                        response: resp,
                        sequence_number: seq,
                    });
                }
            }
            Event::Error(e) => {
                self.terminal = true;
                let error = wire::ResponseError {
                    code: e.code.unwrap_or_else(|| "api_error".to_string()),
                    message: e.message,
                };
                let resp = self.finish_with(&mut out, "failed", Some(error));
                let seq = self.seq();
                out.push(wire::StreamEvent::Failed {
                    response: resp,
                    sequence_number: seq,
                });
            }
        }
        out
    }
}

/// 流式转换，直接产出 SSE 字节（`event: …\ndata: {…}\n\n`，**不含**末尾的
/// `data: [DONE]`——由服务器层的 `frames_with_done` 统一追加）。
pub fn stream(
    ctx: Ctx,
    first: Option<Event>,
    rest: ev::EventStream,
) -> std::pin::Pin<Box<dyn futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send>> {
    let all = rejoin(first, rest);
    Box::pin(futures_util::stream::unfold(
        (all, StreamState::new(ctx), Vec::<Bytes>::new()),
        |(mut input, mut state, mut buf)| async move {
            loop {
                if !buf.is_empty() {
                    let bytes = buf.remove(0);
                    return Some((Ok(bytes), (input, state, buf)));
                }
                match input.next().await {
                    Some(event) => {
                        let events = state.map(event);
                        for e in events {
                            buf.push(encode_event(&e));
                        }
                    }
                    None => return None,
                }
            }
        },
    ))
}

/// 把一个流式事件编码成 SSE 字节：`event: <name>\ndata: {json}\n\n`。
fn encode_event(event: &wire::StreamEvent) -> Bytes {
    let name = event.event_name();
    let data = serde_json::to_string(event).unwrap_or_else(|_| "{}".into());
    Bytes::from(format!("event: {name}\ndata: {data}\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx {
            response_id: "resp_test".into(),
            created_at: 0,
            model: "p/m".into(),
        }
    }

    #[test]
    fn 文本事件序列顺序正确() {
        let mut st = StreamState::new(ctx());
        let e1 = st.map(Event::Text("hi".into()));
        // created + in_progress + output_item.added + content_part.added + delta
        assert_eq!(e1.len(), 5);
        assert!(matches!(e1[0], wire::StreamEvent::Created { .. }));
        assert!(matches!(e1[1], wire::StreamEvent::InProgress { .. }));
        assert!(matches!(e1[2], wire::StreamEvent::OutputItemAdded { .. }));
        assert!(matches!(e1[3], wire::StreamEvent::ContentPartAdded { .. }));
        assert!(matches!(e1[4], wire::StreamEvent::OutputTextDelta { .. }));

        let e2 = st.map(Event::Finish(FinishReason::Stop));
        // text.done + part.done + item.done + completed
        assert_eq!(e2.len(), 4);
        assert!(matches!(e2[3], wire::StreamEvent::Completed { .. }));
    }

    #[test]
    fn 推理先于正文且各自收尾() {
        let mut st = StreamState::new(ctx());
        let r = st.map(Event::Reasoning("think".into()));
        assert!(matches!(r[0], wire::StreamEvent::Created { .. }));
        assert!(matches!(r[1], wire::StreamEvent::InProgress { .. }));
        assert!(matches!(r[2], wire::StreamEvent::OutputItemAdded { .. }));
        assert!(matches!(
            r[3],
            wire::StreamEvent::ReasoningSummaryPartAdded { .. }
        ));
        assert!(matches!(
            r[4],
            wire::StreamEvent::ReasoningSummaryTextDelta { .. }
        ));
        let t = st.map(Event::Text("answer".into()));
        // reasoning done(3) + message 首帧(3: added/part.added/delta)
        assert_eq!(t.len(), 6);
        assert!(matches!(
            t[0],
            wire::StreamEvent::ReasoningSummaryTextDone { .. }
        ));
        assert!(matches!(t[3], wire::StreamEvent::OutputItemAdded { .. }));
    }

    #[test]
    fn 工具调用事件序列正确() {
        let mut st = StreamState::new(ctx());
        let e = st.map(Event::ToolCall(ev::ToolCallDelta {
            index: 0,
            id: Some("call_1".into()),
            name: Some("f".into()),
            arguments: Some("{\"a\":1}".into()),
        }));
        // created+in_progress+added+delta
        assert_eq!(e.len(), 4);
        assert!(matches!(e[2], wire::StreamEvent::OutputItemAdded { .. }));
        assert!(matches!(
            e[3],
            wire::StreamEvent::FunctionCallArgumentsDelta { .. }
        ));
        let f = st.map(Event::Finish(FinishReason::Stop));
        assert!(matches!(
            f[0],
            wire::StreamEvent::FunctionCallArgumentsDone { .. }
        ));
        assert!(matches!(f[1], wire::StreamEvent::OutputItemDone { .. }));
        assert!(matches!(f[2], wire::StreamEvent::Completed { .. }));
    }

    #[test]
    fn 错误事件以_failed_收尾() {
        let mut st = StreamState::new(ctx());
        let _ = st.map(Event::Text("x".into()));
        let e = st.map(Event::Error(ev::UpstreamError {
            code: Some("E1".into()),
            message: "boom".into(),
            kind: ErrorKind::Api,
        }));
        assert!(matches!(e.last(), Some(wire::StreamEvent::Failed { .. })));
    }

    #[tokio::test]
    async fn 非流式聚合包含文本与用量() {
        let cases = [
            Event::Text("a".into()),
            Event::Text("b".into()),
            Event::Usage(ev::Usage {
                prompt_tokens: 3,
                completion_tokens: 2,
                total_tokens: 5,
                cached_tokens: None,
                reasoning_tokens: None,
            }),
            Event::Finish(FinishReason::Stop),
        ];
        let first = cases.first().cloned();
        let rest: ev::EventStream = Box::pin(futures_util::stream::iter(cases[1..].to_vec()));
        let resp = aggregate(ctx(), first, rest).await.unwrap();
        assert_eq!(resp.status, "completed");
        let usage = resp.usage.unwrap();
        assert_eq!(usage.input_tokens, 3);
        assert_eq!(usage.output_tokens, 2);
        assert_eq!(usage.total_tokens, 5);
    }

    #[tokio::test]
    async fn 非流式错误返回错误体() {
        let first = Some(Event::Error(ev::UpstreamError {
            code: None,
            message: "x".into(),
            kind: ErrorKind::RateLimit,
        }));
        let rest: ev::EventStream = Box::pin(futures_util::stream::empty());
        let err = aggregate(ctx(), first, rest).await.unwrap_err();
        assert_eq!(err.error.kind, "rate_limit_error");
    }
}
