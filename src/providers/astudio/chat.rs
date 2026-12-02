//! 对话请求体构造：OpenAI chat 语义 → **Responses API** 语义。
//!
//! 上游只接受 `POST /model-gateway/v1/responses`（OpenAI Responses 线协议），
//! `/chat/completions` 一律 404（见 `provider-info/astudio.md` §对话）。故需做一次
//! 请求翻译：
//!
//! * `messages` → `input`：消息数组。`user`/`assistant`/`system` 直接保留 `role`，
//!   内容为 `[{type:"input_text",text}]` / 图片 `{type:"input_image",image_url}`。
//! * `assistant` 的工具调用 → 拆成 `{type:"function_call",call_id,name,arguments}`；
//!   `tool` 结果 → `{type:"function_call_output",call_id,output}`（均作为顶层 input 项）。
//! * `tools` → `[{type:"function",name,description,parameters}]`（比 chat 少一层 `function`）。
//! * `tool_choice`：Responses 接受 `"auto"`/`"none"`/`"required"`/`{type:"function",name}`。
//!
//! 不发送思考强度：保持上游默认（各模型默认 `high`）。实测正文/工具/图片均正常
//! （`provider-info/astudio.md` §对话）。

use serde_json::{Value, json};

use crate::core::provider::{ChatRequest, Message, Part, Role};

/// 由 [`ChatRequest`] 构造上游请求体。恒发 `stream: true`（非流式由下游聚合）。
pub fn build_body(req: &ChatRequest) -> Value {
    let mut input: Vec<Value> = Vec::new();
    for m in &req.messages {
        input.extend(convert_message(m));
    }

    let mut body = json!({
        "model": req.model,
        "input": input,
        "stream": true,
    });

    if !req.tools.is_empty() {
        body["tools"] = json!(
            req.tools
                .iter()
                .map(|t| {
                    json!({
                        "type": "function",
                        "name": t.name,
                        "description": t.description.clone().unwrap_or_default(),
                        "parameters": t.parameters.clone().unwrap_or_else(|| json!({"type":"object","properties":{}})),
                    })
                })
                .collect::<Vec<_>>()
        );
        if let Some(tc) = tool_choice_json(&req.tool_choice) {
            body["tool_choice"] = tc;
        }
    }

    body
}

/// `tool_choice` → Responses 取值；`Auto` 不发该字段。
fn tool_choice_json(choice: &crate::core::provider::ToolChoice) -> Option<Value> {
    use crate::core::provider::ToolChoice;
    match choice {
        ToolChoice::Auto => None,
        ToolChoice::None => Some(json!("none")),
        ToolChoice::Required => Some(json!("required")),
        ToolChoice::Function(name) => Some(json!({"type": "function", "name": name})),
    }
}

/// 单条消息 → 0..n 个 input 项。
///
/// 普通消息产 1 个 `{role,content}`；带工具调用/结果的 assistant/tool 消息会拆成
/// 对应的 `function_call` / `function_call_output` 项（Responses 把它们当独立顶层项）。
fn convert_message(m: &Message) -> Vec<Value> {
    let mut out = Vec::new();

    // 工具结果消息：tool → function_call_output。
    if m.role == Role::Tool {
        let call_id = m.tool_call_id.clone().unwrap_or_default();
        let output = m
            .parts
            .iter()
            .filter_map(|p| match p {
                Part::Text(t) => Some(t.as_str()),
                Part::Image { .. } => None,
            })
            .collect::<String>();
        out.push(json!({
            "type": "function_call_output",
            "call_id": call_id,
            "output": output,
        }));
        return out;
    }

    // 正文内容（有文本或图片才产消息项）。
    let content = convert_content(&m.parts);
    let has_content = !m.parts.is_empty();
    if has_content || m.tool_calls.is_empty() {
        let role = match m.role {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => unreachable!(),
        };
        out.push(json!({ "role": role, "content": content }));
    }

    // assistant 的工具调用 → function_call 顶层项。
    for c in &m.tool_calls {
        out.push(json!({
            "type": "function_call",
            "call_id": c.id,
            "name": c.name,
            "arguments": c.arguments,
        }));
    }

    out
}

/// 内容 → Responses 内容数组。
///
/// 纯文本且仅一段时给字符串（最兼容）；否则给 `[{type, ...}]` 数组。
fn convert_content(parts: &[Part]) -> Value {
    let only_text = parts.iter().all(|p| matches!(p, Part::Text(_)));
    if only_text && parts.len() <= 1 {
        return Value::String(
            parts
                .iter()
                .filter_map(|p| match p {
                    Part::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect::<String>(),
        );
    }
    Value::Array(
        parts
            .iter()
            .map(|p| match p {
                Part::Text(t) => json!({"type": "input_text", "text": t}),
                Part::Image { url, .. } => json!({"type": "input_image", "image_url": url}),
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::provider::{ToolCall, ToolChoice, ToolSpec};

    fn msg(role: Role, parts: Vec<Part>) -> Message {
        Message {
            role,
            parts,
            tool_calls: vec![],
            tool_call_id: None,
            tool_name: None,
        }
    }

    fn req(messages: Vec<Message>) -> ChatRequest {
        ChatRequest {
            model: "xopglm52".into(),
            messages,
            tools: vec![],
            tool_choice: ToolChoice::Auto,
        }
    }

    #[test]
    fn 纯文本走字符串() {
        let b = build_body(&req(vec![msg(Role::User, vec![Part::Text("你好".into())])]));
        assert_eq!(b["input"][0]["role"], "user");
        assert_eq!(b["input"][0]["content"], "你好");
        assert_eq!(b["stream"], true);
    }

    #[test]
    fn system_保留role() {
        let b = build_body(&req(vec![
            msg(Role::System, vec![Part::Text("be terse".into())]),
            msg(Role::User, vec![Part::Text("hi".into())]),
        ]));
        assert_eq!(b["input"][0]["role"], "system");
    }

    #[test]
    fn 图片走内容数组() {
        let b = build_body(&req(vec![msg(
            Role::User,
            vec![
                Part::Text("看图".into()),
                Part::Image {
                    url: "data:image/png;base64,AA".into(),
                    detail: None,
                },
            ],
        )]));
        let content = b["input"][0]["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "input_text");
        assert_eq!(content[1]["type"], "input_image");
        assert_eq!(content[1]["image_url"], "data:image/png;base64,AA");
    }

    #[test]
    fn 工具定义与选择约束() {
        let mut r = req(vec![msg(Role::User, vec![Part::Text("天气".into())])]);
        r.tools = vec![ToolSpec {
            name: "get_weather".into(),
            description: Some("查天气".into()),
            parameters: Some(serde_json::json!({"type":"object"})),
        }];
        r.tool_choice = ToolChoice::Required;
        let b = build_body(&r);
        // Responses 工具少一层 function。
        assert_eq!(b["tools"][0]["type"], "function");
        assert_eq!(b["tools"][0]["name"], "get_weather");
        assert!(b["tools"][0].get("function").is_none());
        assert_eq!(b["tool_choice"], "required");

        r.tool_choice = ToolChoice::Auto;
        assert!(build_body(&r).get("tool_choice").is_none());

        r.tool_choice = ToolChoice::Function("get_weather".into());
        assert_eq!(build_body(&r)["tool_choice"]["name"], "get_weather");

        r.tools.clear();
        assert!(build_body(&r).get("tools").is_none());
    }

    #[test]
    fn 回传工具调用与结果() {
        let mut assistant = msg(Role::Assistant, vec![]);
        assistant.tool_calls = vec![ToolCall {
            id: "call_1".into(),
            name: "get_weather".into(),
            arguments: r#"{"city":"北京"}"#.into(),
        }];
        let mut tool = msg(Role::Tool, vec![Part::Text("晴".into())]);
        tool.tool_call_id = Some("call_1".into());

        let b = build_body(&req(vec![assistant, tool]));
        let input = b["input"].as_array().unwrap();
        // assistant 只有工具调用、无正文 → 只产一个 function_call 项。
        assert_eq!(input[0]["type"], "function_call");
        assert_eq!(input[0]["call_id"], "call_1");
        assert_eq!(input[0]["name"], "get_weather");
        assert_eq!(input[0]["arguments"], r#"{"city":"北京"}"#);
        // tool → function_call_output。
        assert_eq!(input[1]["type"], "function_call_output");
        assert_eq!(input[1]["call_id"], "call_1");
        assert_eq!(input[1]["output"], "晴");
    }

    #[test]
    fn assistant_带正文与工具调用都产出() {
        let mut a = msg(Role::Assistant, vec![Part::Text("我来查".into())]);
        a.tool_calls = vec![ToolCall {
            id: "c1".into(),
            name: "f".into(),
            arguments: "{}".into(),
        }];
        let b = build_body(&req(vec![a]));
        let input = b["input"].as_array().unwrap();
        assert_eq!(input.len(), 2);
        assert_eq!(input[0]["role"], "assistant");
        assert_eq!(input[0]["content"], "我来查");
        assert_eq!(input[1]["type"], "function_call");
    }
}
