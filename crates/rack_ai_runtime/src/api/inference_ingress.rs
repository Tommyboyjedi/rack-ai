//! Larger JSON envelopes are restricted to scoped inference, not control or speech.
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    http::header::CONTENT_LENGTH,
    middleware::Next,
    response::Response,
};
use std::sync::Arc;
use tokio::sync::Semaphore;

const MAX_INFERENCE_BODY_BYTES: usize = 32 * 1024 * 1024;
// Limit large or unknown-length requests before JSON extraction. The existing
// gateway waiter and active payload budgets continue to apply independently.
pub(super) const LARGE_REQUEST_SLOTS: usize = 2;

pub(super) async fn limit(
    State(slots): State<Arc<Semaphore>>,
    mut request: Request,
    next: Next,
) -> Response {
    if !inference_path(request.uri().path()) || small_body(&request) {
        return next.run(request).await;
    }
    let Ok(_permit) = slots.try_acquire_owned() else {
        return crate::service_error::generic("capacity_large_inference_requests".into());
    };
    DefaultBodyLimit::max(MAX_INFERENCE_BODY_BYTES).apply(&mut request);
    next.run(request).await
}

fn small_body(request: &Request) -> bool {
    request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok())
        .is_some_and(|length| length <= super::MAX_HTTP_BODY_BYTES)
}

fn inference_path(path: &str) -> bool {
    let Some(path) = path
        .strip_prefix("/scoped/")
        .and_then(|path| path.splitn(3, '/').nth(2))
        .and_then(|path| path.strip_prefix("v1/"))
    else {
        return false;
    };
    if matches!(
        path,
        "chat/completions" | "responses" | "chat/completions/preflight"
    ) {
        return true;
    }
    path.strip_prefix("calls/")
        .and_then(|path| path.split_once('/'))
        .is_some_and(|(key, path)| {
            crate::types::valid_id(key) && matches!(path, "chat/completions" | "responses")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_scoped_inference_receives_the_larger_limit() {
        for path in [
            "/scoped/id/key/v1/chat/completions",
            "/scoped/id/key/v1/chat/completions/preflight",
            "/scoped/id/key/v1/responses",
            "/scoped/id/key/v1/calls/call/chat/completions",
            "/scoped/id/key/v1/calls/call/responses",
        ] {
            assert!(inference_path(path), "{path}");
        }
        for path in [
            "/runtime/v1",
            "/scoped/id/key/v1/speech",
            "/scoped/id/key/v1/voices",
            "/scoped/id/key/v1/scopes/namespace",
            "/scoped/id/key/v1/calls/call/speech",
            "/scoped/id/key/v1/calls/call/chat/completions/preflight",
        ] {
            assert!(!inference_path(path), "{path}");
        }
    }
}
