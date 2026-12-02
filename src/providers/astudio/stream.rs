//! 上游 Responses SSE 事件 → 内部事件。
//!
//! 上游是 **OpenAI Responses 流式协议**：每帧带 `event:` 名，`data` 是事件对象。
//! 关键事件（实测见 `provider-info/astudio.md` §对话）：
//!
//! ```text
//! event: response.output_text.delta        data: {delta, output_index, content_index}
//! event: response.reasoning_summary_text.delta data: {delta, ...}
//! event: response.output_item.added         data: {item:{type:"function_call",call_id,name,...},output_index}
//! event: response.function_call_arguments.delta data: {delta, output_index}
//! event: response.completed                 data: {response:{usage:{...}}}
//! ```
//!
//! # 工具调用索引重映射
//!
//! `output_index` 是「输出项位置」：若前面有 reasoning 项，function_call 可能是
//! `output_index=1`。但下游 OpenAI chunk 的 `tool_calls[].index` 必须从 0 连续编号，
//! 否则客户端会把第一个工具调用当成第 2 个。故用 [`FrameParser`] 维护
//! `output_index → 工具序号(0,1,…)` 的映射。

use std::collections::HashMap;

use serde_json::Value;

use crate::core::events::{ErrorKind, Event, FinishReason, ToolCallDelta, UpstreamError, Usage};
use crate::core::sse::SseEvent;

/// 有状态帧解析器（工具调用索引重映射需要跨帧状态）。
#[derive(Default)]
pub struct FrameParser {
    /// `output_index` → 已分配的工具序号。
    tool_index: HashMap<u64, u32>,
    /// 下一个工具序号。
    next_tool: u32,
}

impl FrameParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// 解析单帧，产出 0..n 个事件。
    pub fn parse(&mut self, ev: &SseEvent) -> Vec<Event> {
        let data = ev.data.trim();
        if data.is_empty() || data == "[DONE]" {
            return Vec::new();
        }
        let v: Value = match serde_json::from_str(data) {
            Ok(v) => v,
            Err(e) => {
                return vec![Event::Error(UpstreamError {
                    code: None,
                    message: format!("上游返回非 JSON 帧: {e}"),
                    kind: ErrorKind::Api,
                })];
            }
        };

        // 事件名优先取 `event:` 行，回退到 data 内的 `type`。
        let name = if ev.event.is_empty() {
            v.get("type").and_then(Value::as_str).unwrap_or("")
        } else {
            ev.event.as_str()
        };

        match name {
            "response.output_text.delta" => text_delta(&v),
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                reasoning_delta(&v)
            }
            "response.output_item.added" => self.output_item_added(&v),
            "response.function_call_arguments.delta" => self.function_args_delta(&v),
            "response.completed" => completed(&v, FinishReason::Stop),
            "response.incomplete" => incomplete(&v),
            "response.failed" => vec![failed(&v)],
            "error" => vec![top_level_error(&v)],
            // 其余（created/in_progress/content_part.*/output_text.done/
            // output_item.done/reasoning_summary_part.*/function_call_arguments.done）
            // 无需转成事件：内容已由对应 delta 帧送出，终止由 completed 收尾。
            _ => Vec::new(),
        }
    }

    /// `output_item.added`：仅 `function_call` 项产工具调用（含 id/name）。
    fn output_item_added(&mut self, v: &Value) -> Vec<Event> {
        let Some(item) = v.get("item") else {
            return Vec::new();
        };
        if item.get("type").and_then(Value::as_str) != Some("function_call") {
            return Vec::new();
        }
        let output_index = v.get("output_index").and_then(Value::as_u64).unwrap_or(0);
        let index = self.assign_index(output_index);
        let id = item
            .get("call_id")
            .or_else(|| item.get("id"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        // 部分上游在此帧就带完整 arguments；带了就当首片参数送出。
        let arguments = item
            .get("arguments")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        vec![Event::ToolCall(ToolCallDelta {
            index,
            id,
            name,
            arguments,
        })]
    }

    /// `function_call_arguments.delta`：参数分片。
    fn function_args_delta(&mut self, v: &Value) -> Vec<Event> {
        let delta = v
            .get("delta")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let Some(delta) = delta else {
            return Vec::new();
        };
        let output_index = v.get("output_index").and_then(Value::as_u64).unwrap_or(0);
        let index = self.assign_index(output_index);
        vec![Event::ToolCall(ToolCallDelta {
            index,
            id: None,
            name: None,
            arguments: Some(delta.to_string()),
        })]
    }

    fn assign_index(&mut self, output_index: u64) -> u32 {
        if let Some(i) = self.tool_index.get(&output_index) {
            return *i;
        }
        let i = self.next_tool;
        self.next_tool += 1;
        self.tool_index.insert(output_index, i);
        i
    }
}

fn text_delta(v: &Value) -> Vec<Event> {
    v.get("delta")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| vec![Event::Text(s.to_string())])
        .unwrap_or_default()
}

fn reasoning_delta(v: &Value) -> Vec<Event> {
    v.get("delta")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| vec![Event::Reasoning(s.to_string())])
        .unwrap_or_default()
}

/// `response.completed`：用量 + 正常结束。
fn completed(v: &Value, finish: FinishReason) -> Vec<Event> {
    let mut out = Vec::new();
    if let Some(usage) = v.get("response").and_then(|r| r.get("usage")) {
        out.push(Event::Usage(parse_usage(usage)));
    }
    out.push(Event::Finish(finish));
    out
}

/// `response.incomplete`：未正常结束（多为输出长度超限）。
fn incomplete(v: &Value) -> Vec<Event> {
    let reason = v
        .get("response")
        .and_then(|r| r.get("incomplete_details"))
        .and_then(|d| d.get("reason"))
        .and_then(Value::as_str);
    let finish = match reason {
        Some("max_output_tokens") => FinishReason::Length,
        Some("content_filter") => FinishReason::ContentFilter,
        _ => FinishReason::Other,
    };
    completed(v, finish)
}

/// `response.failed`：`response.error.{code,message}`。
fn failed(v: &Value) -> Event {
    let err = v
        .get("response")
        .and_then(|r| r.get("error"))
        .cloned()
        .unwrap_or(Value::Null);
    error_from(&err)
}

/// 顶层 `error` 事件：`{code,message,type}`。
fn top_level_error(v: &Value) -> Event {
    let err = v.get("error").cloned().unwrap_or_else(|| v.clone());
    error_from(&err)
}

/// 从错误对象构造 [`Event`]，按码/类型分类。
fn error_from(err: &Value) -> Event {
    let code = err
        .get("code")
        .map(|c| c.to_string().trim_matches('"').to_string())
        .filter(|s| !s.is_empty() && s != "null");
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("上游返回错误")
        .to_string();
    let kind = classify(&code, err.get("type").and_then(Value::as_str));
    Event::Error(UpstreamError {
        code,
        message,
        kind,
    })
}

fn classify(code: &Option<String>, ty: Option<&str>) -> ErrorKind {
    if let Some(c) = code {
        match c.as_str() {
            // 登录态失效 / 无权限。
            "invalid_api_key" | "unauthorized" | "401" | "403" => return ErrorKind::Authentication,
            "rate_limit_exceeded" | "insufficient_quota" | "429" => return ErrorKind::RateLimit,
            "invalid_prompt" | "invalid_request_error" | "400" | "model_not_found" => {
                return ErrorKind::InvalidRequest;
            }
            _ => {}
        }
    }
    match ty {
        Some("authentication_error") => ErrorKind::Authentication,
        Some("rate_limit_error") | Some("insufficient_quota") => ErrorKind::RateLimit,
        Some("invalid_request_error") => ErrorKind::InvalidRequest,
        _ => ErrorKind::Api,
    }
}

fn parse_usage(u: &Value) -> Usage {
    let get = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
    Usage {
        prompt_tokens: get("input_tokens"),
        completion_tokens: get("output_tokens"),
        total_tokens: get("total_tokens"),
        cached_tokens: u
            .get("input_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_u64),
        reasoning_tokens: u
            .get("output_tokens_details")
            .and_then(|d| d.get("reasoning_tokens"))
            .and_then(Value::as_u64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(p: &mut FrameParser, event: &str, data: &str) -> Vec<Event> {
        p.parse(&SseEvent {
            event: event.to_string(),
            data: data.to_string(),
        })
    }

    #[test]
    fn 正文增量() {
        let ev = parse(
            &mut FrameParser::new(),
            "response.output_text.delta",
            r#"{"delta":"你好","output_index":0,"content_index":0}"#,
        );
        assert!(matches!(&ev[0], Event::Text(t) if t == "你好"));
    }

    #[test]
    fn 思考增量() {
        let ev = parse(
            &mut FrameParser::new(),
            "response.reasoning_summary_text.delta",
            r#"{"delta":"思考","output_index":0,"summary_index":0}"#,
        );
        assert!(matches!(&ev[0], Event::Reasoning(s) if s == "思考"));
    }

    #[test]
    fn 工具调用索引重映射() {
        let mut p = FrameParser::new();
        // reasoning 项占 output_index 0；function_call 是 output_index 1。
        let added = parse(
            &mut p,
            "response.output_item.added",
            r#"{"item":{"type":"function_call","call_id":"call_x","name":"get_weather","arguments":""},"output_index":1}"#,
        );
        match &added[0] {
            Event::ToolCall(t) => {
                assert_eq!(t.index, 0, "应重映射为工具序号 0");
                assert_eq!(t.id.as_deref(), Some("call_x"));
                assert_eq!(t.name.as_deref(), Some("get_weather"));
            }
            _ => panic!("应为 ToolCall"),
        }
        // 参数分片：同一 output_index=1 → 仍是工具序号 0。
        let d = parse(
            &mut p,
            "response.function_call_arguments.delta",
            r#"{"delta":"{\"city\"","output_index":1}"#,
        );
        match &d[0] {
            Event::ToolCall(t) => {
                assert_eq!(t.index, 0);
                assert_eq!(t.arguments.as_deref(), Some(r#"{"city""#));
            }
            _ => panic!("应为 ToolCall"),
        }
    }

    #[test]
    fn 完成帧产出usage与finish() {
        let ev = parse(
            &mut FrameParser::new(),
            "response.completed",
            r#"{"response":{"usage":{"input_tokens":12,"output_tokens":7,"total_tokens":19,"input_tokens_details":{"cached_tokens":3},"output_tokens_details":{"reasoning_tokens":2}}}}"#,
        );
        assert_eq!(ev.len(), 2);
        match &ev[0] {
            Event::Usage(u) => {
                assert_eq!(u.prompt_tokens, 12);
                assert_eq!(u.completion_tokens, 7);
                assert_eq!(u.total_tokens, 19);
                assert_eq!(u.cached_tokens, Some(3));
                assert_eq!(u.reasoning_tokens, Some(2));
            }
            _ => panic!("应为 Usage"),
        }
        assert!(matches!(&ev[1], Event::Finish(FinishReason::Stop)));
    }

    #[test]
    fn 未完成帧映射长度() {
        let ev = parse(
            &mut FrameParser::new(),
            "response.incomplete",
            r#"{"response":{"incomplete_details":{"reason":"max_output_tokens"},"usage":{"input_tokens":1,"output_tokens":2,"total_tokens":3}}}"#,
        );
        assert!(matches!(
            ev.last(),
            Some(Event::Finish(FinishReason::Length))
        ));
    }

    #[test]
    fn 失败帧产出错误事件() {
        let ev = parse(
            &mut FrameParser::new(),
            "response.failed",
            r#"{"response":{"error":{"code":"rate_limit_exceeded","message":"too many"}}}"#,
        );
        match &ev[0] {
            Event::Error(e) => {
                assert_eq!(e.kind, ErrorKind::RateLimit);
                assert_eq!(e.code.as_deref(), Some("rate_limit_exceeded"));
                assert_eq!(e.message, "too many");
            }
            _ => panic!("应为 Error"),
        }
    }

    #[test]
    fn 请求非法归为参数错误() {
        let ev = parse(
            &mut FrameParser::new(),
            "error",
            r#"{"error":{"code":"invalid_prompt","message":"invalid request","type":"invalid_request_error"}}"#,
        );
        match &ev[0] {
            Event::Error(e) => assert_eq!(e.kind, ErrorKind::InvalidRequest),
            _ => panic!(),
        }
    }

    #[test]
    fn 无关帧不产事件() {
        let mut p = FrameParser::new();
        for name in [
            "response.created",
            "response.in_progress",
            "response.content_part.added",
            "response.output_text.done",
            "response.output_item.done",
        ] {
            assert!(parse(&mut p, name, "{}").is_empty(), "{name} 不应产事件");
        }
    }

    #[test]
    fn 非json帧报错() {
        let ev = parse(
            &mut FrameParser::new(),
            "response.output_text.delta",
            "not json",
        );
        assert!(matches!(&ev[0], Event::Error(_)));
    }
}
