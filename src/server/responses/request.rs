//! OpenAI Responses 请求 → 供应商无关请求。
//!
//! 转换规则（对齐 chat 侧 [`super::super::openai::request`] 的语义）：
//! * `input`：纯字符串 = 一条 user 消息；数组 = 输入项序列，逐项映射；
//! * `instructions`：等价于最前面的一条 system 消息；
//! * `tools`：只认扁平的 `{type:"function",name,description,parameters}`；
//!   其余类型（内置 `web_search`/`file_search`/`computer`/`code_interpreter`、
//!   `mcp`/`custom`、以及 Codex CLI 的 `namespace` 分组等）**忽略**，不报错——
//!   这些工具本服务器无法转发，忽略后模型仍能正常对话与调用 `function` 工具；
//! * `tool_choice`：复用 chat 侧的解析（`auto`/`none`/`required`/指定函数）。
//!
//! 明确报错（`ConvertError`）的情形——这些字段在 Responses 里有语义、但在
//! 本服务器无状态/无对应上游能力，静默丢弃会让语义悄悄错乱，故一律 400：
//! * `previous_response_id`（无状态，做不到续轮）；
//! * 未知的输入项类型、未知的内容片段类型（如 `input_file`）。
//!
//! `input` 里的 `reasoning` 项（上一轮模型产出的思考，codex 等客户端会原样
//! 回传）**忽略**：Chat 协议无对应输入字段，上游也不依赖它。

use crate::core::provider as p;

use super::types as wire;

/// 转换失败原因。
#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    #[error("input 为空")]
    EmptyInput,
    #[error("previous_response_id 在本服务器不可用（无状态，无法续轮）")]
    PreviousResponseId,
    #[error("不支持的 input item 类型")]
    UnsupportedItem,
    #[error("第 {0} 条消息缺少 content")]
    MissingContent(usize),
    #[error("不支持的 content 片段类型")]
    UnsupportedPart,
    #[error("function 工具缺少 name")]
    MissingToolName,
    #[error("function_call_output 的 output 不是字符串")]
    BadCallOutput,
}

/// 内容片段里的图片。
fn image_part(url: String, detail: Option<String>) -> p::Part {
    p::Part::Image { url, detail }
}

pub fn to_provider_request(
    model: String,
    req: wire::ResponseRequest,
) -> Result<p::ChatRequest, ConvertError> {
    if req.previous_response_id.is_some() {
        return Err(ConvertError::PreviousResponseId);
    }

    let mut messages: Vec<p::Message> = Vec::new();

    // `instructions` 等价于最前面的一条 system 消息。
    if let Some(ins) = req.instructions.as_deref()
        && !ins.trim().is_empty()
    {
        messages.push(p::Message {
            role: p::Role::System,
            parts: vec![p::Part::Text(ins.to_string())],
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_name: None,
        });
    }

    match req.input {
        // 纯字符串 = 一条 user 消息。
        Some(wire::Input::Text(t)) => {
            if t.trim().is_empty() {
                return Err(ConvertError::EmptyInput);
            }
            messages.push(p::Message {
                role: p::Role::User,
                parts: vec![p::Part::Text(t)],
                tool_calls: Vec::new(),
                tool_call_id: None,
                tool_name: None,
            });
        }
        Some(wire::Input::Items(items)) => {
            if items.is_empty() {
                return Err(ConvertError::EmptyInput);
            }
            for (idx, item) in items.into_iter().enumerate() {
                match item {
                    wire::InputItem::Message(m) => {
                        let role = match m.role.as_str() {
                            "user" => p::Role::User,
                            "system" | "developer" => p::Role::System,
                            "assistant" => p::Role::Assistant,
                            // 消息项只允许 user/system/developer/assistant：
                            // 其余角色（含 tool）视为不支持。
                            _ => return Err(ConvertError::UnsupportedItem),
                        };
                        let mut parts = Vec::new();
                        match m.content {
                            Some(wire::MessageContent::Text(t)) => {
                                parts.push(p::Part::Text(t));
                            }
                            Some(wire::MessageContent::Parts(ps)) => {
                                for part in ps {
                                    match part {
                                        wire::ContentPart::InputText { text }
                                        | wire::ContentPart::OutputText { text } => {
                                            parts.push(p::Part::Text(text));
                                        }
                                        wire::ContentPart::InputImage { image_url, detail } => {
                                            parts.push(image_part(image_url, detail))
                                        }
                                        wire::ContentPart::InputFile { .. } => {
                                            return Err(ConvertError::UnsupportedPart);
                                        }
                                    }
                                }
                            }
                            None => {}
                        }
                        if parts.is_empty() && matches!(role, p::Role::User | p::Role::System) {
                            return Err(ConvertError::MissingContent(idx));
                        }
                        messages.push(p::Message {
                            role,
                            parts,
                            tool_calls: Vec::new(),
                            tool_call_id: None,
                            tool_name: None,
                        });
                    }
                    wire::InputItem::FunctionCall(tc) => {
                        // 已有同 call_id 的 assistant 消息时把调用并入其 tool_calls，
                        // 否则补一条只有 tool_calls 的 assistant 消息（上游多数要求
                        // assistant 的 tool_calls 与后续 tool 消息相邻）。
                        let call = p::ToolCall {
                            id: tc.call_id.clone(),
                            name: tc.name,
                            arguments: tc.arguments.unwrap_or_else(|| "{}".to_string()),
                        };
                        let slot = match messages.last_mut() {
                            Some(last) if last.role == p::Role::Assistant => Some(last),
                            _ => None,
                        };
                        match slot {
                            Some(last) => last.tool_calls.push(call),
                            None => messages.push(p::Message {
                                role: p::Role::Assistant,
                                parts: Vec::new(),
                                tool_calls: vec![call],
                                tool_call_id: None,
                                tool_name: None,
                            }),
                        }
                    }
                    wire::InputItem::FunctionCallOutput(out) => {
                        let text = match out.output {
                            serde_json::Value::String(s) => s,
                            // 上游形态可能是结构化值；不静默丢，明确报错。
                            _ => return Err(ConvertError::BadCallOutput),
                        };
                        messages.push(p::Message {
                            role: p::Role::Tool,
                            parts: vec![p::Part::Text(text)],
                            tool_calls: Vec::new(),
                            tool_call_id: Some(out.call_id),
                            tool_name: None,
                        });
                    }
                    wire::InputItem::Other(v) => {
                        // 上一轮模型产出的思考项：本服务器不持久化思考内容，
                        // 上游 Chat 协议也无对应输入字段，直接忽略。
                        if v.get("type").and_then(|t| t.as_str()) == Some("reasoning") {
                            continue;
                        }
                        return Err(ConvertError::UnsupportedItem);
                    }
                }
            }
        }
        None => return Err(ConvertError::EmptyInput),
    }

    let mut tools = Vec::new();
    for t in req.tools.unwrap_or_default() {
        // 非 function 工具（hosted tools、namespace 分组等）本服务器无法转发，忽略。
        if t.kind != "function" {
            continue;
        }
        let name = t.name.ok_or(ConvertError::MissingToolName)?;
        tools.push(p::ToolSpec {
            name,
            description: t.description,
            parameters: t.parameters,
        });
    }

    let tool_choice = p::ToolChoice::from_json(req.tool_choice.as_ref());

    // 保留 `tool_call_id` 在消息上的语义：FunctionCallOutput 已带 tool_call_id。
    let _ = &mut messages;

    Ok(p::ChatRequest {
        model,
        messages,
        tools,
        tool_choice,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(v: serde_json::Value) -> Result<p::ChatRequest, ConvertError> {
        let req: wire::ResponseRequest = serde_json::from_value(v).unwrap();
        to_provider_request("m".into(), req)
    }

    #[test]
    fn 纯字符串_input_变成_user_消息() {
        let req = parse(json!({"model":"x/y","input":"hello"})).unwrap();
        assert_eq!(req.messages.len(), 1);
        assert_eq!(req.messages[0].role, p::Role::User);
        assert!(matches!(&req.messages[0].parts[0], p::Part::Text(t) if t == "hello"));
    }

    #[test]
    fn instructions_变成_system_消息() {
        let req = parse(json!({"model":"x/y","instructions":"sys","input":"hi"})).unwrap();
        assert_eq!(req.messages.len(), 2);
        assert_eq!(req.messages[0].role, p::Role::System);
        assert_eq!(req.messages[1].role, p::Role::User);
    }

    #[test]
    fn input_数组解析文本与图片() {
        let req = parse(json!({
            "model":"x/y",
            "input":[{"type":"message","role":"user","content":[
                {"type":"input_text","text":"look"},
                {"type":"input_image","image_url":"data:image/png;base64,AAAA"}
            ]}]
        }))
        .unwrap();
        assert_eq!(req.messages.len(), 1);
        assert_eq!(req.messages[0].parts.len(), 2);
        assert!(
            matches!(&req.messages[0].parts[1], p::Part::Image { url, .. } if url.starts_with("data:image/png"))
        );
    }

    #[test]
    fn function_call_与_output_相邻() {
        let req = parse(json!({
            "model":"x/y",
            "input":[
                {"type":"message","role":"user","content":"weather?"},
                {"type":"function_call","call_id":"call_1","name":"get_weather","arguments":"{\"city\":\"Paris\"}"},
                {"type":"function_call_output","call_id":"call_1","output":"18C"}
            ]
        }))
        .unwrap();
        assert_eq!(req.messages.len(), 3);
        assert_eq!(req.messages[1].role, p::Role::Assistant);
        assert_eq!(req.messages[1].tool_calls.len(), 1);
        assert_eq!(req.messages[1].tool_calls[0].name, "get_weather");
        assert_eq!(req.messages[2].role, p::Role::Tool);
        assert_eq!(req.messages[2].tool_call_id.as_deref(), Some("call_1"));
    }

    #[test]
    fn 不支持的_tool_类型被忽略() {
        let req = parse(json!({
            "model":"x/y","input":"hi",
            "tools":[
                {"type":"web_search"},
                {"type":"namespace","name":"ns","tools":[
                    {"type":"function","name":"nested","parameters":{}}
                ]},
                {"type":"function","name":"f","parameters":{}}
            ]
        }))
        .unwrap();
        // 只剩平铺的 function 工具。
        assert_eq!(req.tools.len(), 1);
        assert_eq!(req.tools[0].name, "f");
    }

    #[test]
    fn previous_response_id_被拒绝() {
        let e = parse(json!({"model":"x/y","input":"hi","previous_response_id":"resp_1"}));
        assert!(matches!(e, Err(ConvertError::PreviousResponseId)));
    }

    #[test]
    fn function_工具扁平形态可解析() {
        let req = parse(json!({
            "model":"x/y","input":"hi",
            "tools":[{"type":"function","name":"f","description":"d",
                      "parameters":{"type":"object","properties":{}}}]
        }))
        .unwrap();
        assert_eq!(req.tools.len(), 1);
        assert_eq!(req.tools[0].name, "f");
    }

    #[test]
    fn reasoning_输入项被忽略() {
        let req = parse(json!({
            "model":"x/y",
            "input":[
                {"type":"message","role":"user","content":"hi"},
                {"type":"reasoning","id":"rs_1","summary":[{"type":"summary_text","text":"thinking"}],"content":null,"encrypted_content":null},
                {"type":"message","role":"user","content":"again"}
            ]
        }))
        .unwrap();
        // reasoning 项被跳过，两条 user 消息都在。
        assert_eq!(req.messages.len(), 2);
        assert_eq!(req.messages[0].role, p::Role::User);
        assert_eq!(req.messages[1].role, p::Role::User);
    }

    #[test]
    fn 未知_input_item_类型报错() {
        let e = parse(json!({"model":"x/y","input":[{"type":"something_else"}]}));
        assert!(matches!(e, Err(ConvertError::UnsupportedItem)));
    }
}
