//! OpenAI Responses API（`POST /v1/responses`）：
//!
//! * 线格式类型在 [`types`]；
//! * 请求 → 供应商无关请求在 [`request`]；
//! * 供应商事件流 → Responses 响应/SSE 在 [`translate`]。
//!
//! 与 `/v1/chat/completions` 共用同一套供应商实现与 `Registry::route`，
//! 供应商层完全不感知本接口。无状态：不保存响应，不支持
//! `previous_response_id`（明确 400），也不提供 `GET /v1/responses/{id}`。

pub mod request;
pub mod translate;
pub mod types;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;

use crate::core::registry::Registry;
use crate::server::AppState;
use crate::server::openai::error_response;

/// 生成一个 OpenAI 风格错误响应。
fn json_error(
    status: StatusCode,
    message: impl Into<String>,
    kind: &str,
    code: Option<String>,
) -> Response {
    error_response(status, message, kind, code)
}

/// `POST /v1/responses`。
pub async fn create_response(State(app): State<AppState>, body: String) -> Response {
    let req: types::ResponseRequest = match serde_json::from_str(&body) {
        Ok(r) => r,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("请求体解析失败: {e}"),
                "invalid_request_error",
                None,
            );
        }
    };

    // 路由 `供应商id/模型名`。
    let (provider_id, model) = match Registry::route(&req.model) {
        Some(r) => (r.provider.to_string(), r.model.to_string()),
        None => {
            return json_error(
                StatusCode::BAD_REQUEST,
                format!("模型名须为 `供应商id/模型名`，收到 `{}`", req.model),
                "invalid_request_error",
                Some("model_not_found".into()),
            );
        }
    };
    let Some(provider) = app.registry.get(&provider_id) else {
        return json_error(
            StatusCode::BAD_REQUEST,
            format!("未知供应商 `{provider_id}`"),
            "invalid_request_error",
            Some("model_not_found".into()),
        );
    };

    let stream = req.stream;
    let requested_model = req.model.clone();

    let mut preq = match request::to_provider_request(model, req) {
        Ok(p) => p,
        Err(e) => {
            return json_error(
                StatusCode::BAD_REQUEST,
                e.to_string(),
                "invalid_request_error",
                None,
            );
        }
    };

    // 自定义系统提示词：与 chat 侧一致地追加（见 `crate::server::prompt`）。
    if let Some(prompt) = crate::server::prompt::load(&app.root, &provider_id) {
        crate::server::prompt::apply(&mut preq, &prompt);
    }

    let ctx = translate::Ctx {
        response_id: translate::gen_response_id(),
        created_at: crate::core::clock::now_secs() as u64,
        model: requested_model,
    };

    // 与 chat 侧共用同一份 per-provider 节流器。
    let _throttle_permit = if let Some(throttle) = app.throttles.get(provider_id.as_str()) {
        throttle.acquire().await
    } else {
        crate::core::throttle::Permit::none()
    };

    let events = match provider.chat(preq).await {
        Ok(s) => s,
        Err(e) => {
            let status = StatusCode::from_u16(translate::provider_err_status(&e))
                .unwrap_or(StatusCode::BAD_GATEWAY);
            return (status, axum::Json(translate::provider_err_body(&e))).into_response();
        }
    };

    // peek 首帧：错误且在内容之前 → 仍可返回 HTTP 错误码。
    let (first, rest) = {
        let mut s = events;
        let first = s.next().await;
        (first, s)
    };
    if let Some(ev) = &first
        && let Some((status, body)) = translate::classify_first(ev)
    {
        let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
        return (status, axum::Json(body)).into_response();
    }

    if !stream {
        return match translate::aggregate(ctx, first, rest).await {
            Ok(resp) => axum::Json(resp).into_response(),
            Err(body) => {
                let status = translate::status_for_error_type(&body.error.kind);
                (status, axum::Json(body)).into_response()
            }
        };
    }

    // 流式：SSE 编码，`[DONE]` 统一在末尾追加（与 chat 侧一致）。
    let out = translate::stream(ctx, first, rest);
    let guarded = futures_util::stream::unfold(
        (out, Some(_throttle_permit)),
        |(mut out, permit)| async move { out.next().await.map(|item| (item, (out, permit))) },
    );
    let body = axum::body::Body::from_stream(crate::server::frames_with_done(guarded));

    Response::builder()
        .status(StatusCode::OK)
        .header(axum::http::header::CONTENT_TYPE, "text/event-stream")
        .header(axum::http::header::CACHE_CONTROL, "no-cache")
        .header(axum::http::header::CONNECTION, "keep-alive")
        .body(body)
        .expect("SSE 响应构造失败")
}
