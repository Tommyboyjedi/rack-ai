mod inference_ingress;

use crate::{
    admission::Admission,
    control::{Control, ControlContext},
    service::Service,
    types::*,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Discover,
    Reserve {
        request: crate::reservation::Reserve,
    },
    RefreshReservation {
        reservation_id: String,
    },
    InspectReservation {
        reservation_id: String,
    },
    ReleaseReservation {
        reservation_id: String,
    },
    CancelReservation {
        reservation_id: String,
    },
    SubmitWork {
        request: crate::work_payload::Work,
    },
    InspectWork {
        work_id: String,
    },
    InspectWorkExecution {
        work_id: String,
    },
    GetWorkArtifact {
        artifact_id: String,
    },
    CancelWork {
        work_id: String,
    },
    Acquire {
        request: Acquire,
    },
    Inspect {
        reservation_id: String,
    },
    Control {
        reservation_id: String,
        request: Control,
    },
    Infer {
        request: Box<Inference>,
    },
    Result {
        invocation_id: String,
    },
    Cancel {
        invocation_id: String,
    },
    Reconcile {
        invocation_id: String,
    },
}
pub(crate) const MAX_HTTP_BODY_BYTES: usize = 1024 * 1024;

pub fn router(service: Arc<Service>) -> Router {
    let ingress = Arc::new(tokio::sync::Semaphore::new(
        inference_ingress::LARGE_REQUEST_SLOTS,
    ));
    Router::new()
        .route("/runtime/v1", post(handle))
        .route("/runtime/v1/contract", get(crate::contract::handle))
        .route(
            "/runtime/v1/voices/register",
            post(crate::voice_registration::handle).layer(DefaultBodyLimit::max(
                crate::voice_registration::MAX_FORM_BYTES,
            )),
        )
        .route(
            "/scoped/{id}/{generation}/v1/chat/completions/preflight",
            post(crate::input_preflight::handle).layer(axum::middleware::from_fn_with_state(
                Arc::clone(&ingress),
                inference_ingress::limit,
            )),
        )
        .route(
            "/scoped/{id}/{generation}/v1/invocations/{invocation}",
            get(crate::scoped_gateway::status),
        )
        .route(
            "/scoped/{id}/{generation}/v1/{*path}",
            post(crate::scoped_gateway::handle).layer(axum::middleware::from_fn_with_state(
                ingress,
                inference_ingress::limit,
            )),
        )
        .route(
            "/scoped/{id}/{generation}/v1/scopes/{namespace}",
            post(crate::workspace_scope_api::handle),
        )
        .layer(DefaultBodyLimit::max(MAX_HTTP_BODY_BYTES))
        .with_state(service)
}
async fn handle(
    State(service): State<Arc<Service>>,
    headers: HeaderMap,
    request: Result<Json<Request>, axum::extract::rejection::JsonRejection>,
) -> (StatusCode, Json<Value>) {
    let source = match authenticate(&service.config, &headers) {
        Ok(source) => source,
        Err(_) => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({"schema": VERSION, "error":"unauthorized"})),
            );
        }
    };
    let request = match request {
        Ok(Json(request)) => request,
        Err(error) => {
            return (
                error.status(),
                Json(
                    json!({"schema":VERSION,"error":"invalid_request","detail":error.body_text()}),
                ),
            );
        }
    };
    let slots = if matches!(
        request,
        Request::Acquire { .. }
            | Request::Infer { .. }
            | Request::Reserve { .. }
            | Request::RefreshReservation { .. }
            | Request::SubmitWork { .. }
    ) {
        &service.admission_slots
    } else {
        &service.control_slots
    };
    let Ok(_permit) = slots.clone().try_acquire_owned() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({"schema":VERSION,"error":"capacity_api_workers"})),
        );
    };
    let result = tokio::task::spawn_blocking(move || execute(&service, (&source, request))).await;
    match result {
        Ok(Ok(value)) => (StatusCode::OK, Json(value)),
        Ok(Err(error)) => {
            let status = match error.as_str() {
                "capacity_pending_global"
                | "capacity_pending_reservation"
                | "capacity_active_evidence"
                | "capacity_active_control"
                | "capacity_active_payload" => StatusCode::TOO_MANY_REQUESTS,
                "not_found" => StatusCode::NOT_FOUND,
                "source_spoofing" | "qualification_mode_denied" => StatusCode::FORBIDDEN,
                "identity_conflict"
                | "stale_generation"
                | "stale_generation_or_profile"
                | "reservation_not_dispatchable"
                | "reservation_preempting"
                | "reservation_preempted"
                | "reservation_terminal" => StatusCode::CONFLICT,
                _ => StatusCode::BAD_REQUEST,
            };
            (status, Json(json!({"schema": VERSION, "error":error})))
        }
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"schema":VERSION,"error":"receiver_failure"})),
        ),
    }
}
fn execute(service: &Service, call: (&crate::config::Source, Request)) -> Result<Value, String> {
    let (source, request) = call;
    let reservation_action = if matches!(&request, Request::CancelReservation { .. }) {
        crate::control::Action::Cancel
    } else {
        crate::control::Action::Release
    };
    if matches!(&request, Request::Infer { request } if request.work.is_some()) {
        return Err("use_submit_work".into());
    }
    if matches!(&request, Request::Infer { request }
        if request.payload.as_ref().is_some_and(|p| p.protocol == crate::protocol::Protocol::Speech))
    {
        return Err("use_scoped_speech_gateway".into());
    }
    let value = match request {
        Request::Discover => {
            json!({
                "tags": service.config.profiles.iter().map(profile_summary).collect::<Vec<_>>(),
                "priorities":["low","medium","high","paramount"],
                "default_priority":"low",
                "model_interaction_diagnostics":crate::interaction_diagnostics::supported(),
                "work_execution_contract": {
                    "version": crate::work_execution_view::CONTRACT_VERSION,
                    "operations": ["inspect_work_execution", "get_work_artifact"],
                    "artifact_authorization": "owner_checked_opaque_id"
                }
            })
        }
        Request::Reserve { request } => {
            (crate::reservation_admission::ReservationAdmission { service, source })
                .reserve(request)?
        }
        Request::RefreshReservation { reservation_id } => {
            crate::reservation_refresh::refresh(service, (&source.source, &reservation_id))?
        }
        Request::InspectReservation { reservation_id } => {
            crate::reservation_view::inspect(service, (&source.source, &reservation_id))?
        }
        Request::ReleaseReservation { reservation_id }
        | Request::CancelReservation { reservation_id } => {
            crate::control::reservation_control(
                service,
                (&source.source, &reservation_id, reservation_action),
            )?;
            crate::reservation_view::inspect(service, (&source.source, &reservation_id))?
        }
        Request::SubmitWork { request } => {
            let id = request.work_id.clone();
            (crate::work::WorkSubmission { service }).submit((&source.source, request))?;
            crate::work::inspect(service, (&source.source, &id))?
        }
        Request::InspectWork { work_id } => {
            crate::work::inspect(service, (&source.source, &work_id))?
        }
        Request::InspectWorkExecution { work_id } => {
            crate::work_execution_view::inspect(service, (&source.source, &work_id))?
        }
        Request::GetWorkArtifact { artifact_id } => {
            crate::work_execution_view::artifact(service, (&source.source, &artifact_id))?
        }
        Request::CancelWork { work_id } => {
            crate::work::cancel(service, (&source.source, &work_id))?
        }
        Request::Acquire { request } => public(Admission { service, source }.acquire(request)?)?,
        Request::Inspect { reservation_id } => {
            public(service.inspect(&source.source, &reservation_id)?)?
        }
        Request::Control {
            reservation_id,
            request,
        } => public(
            (crate::control::ReservationControl { service }).control(ControlContext {
                owner: &source.source,
                id: &reservation_id,
                request,
            })?,
        )?,
        Request::Infer { request } => public_invocation(
            (crate::inference::Submission { service }).submit(&source.source, *request)?,
        )?,
        Request::Result { invocation_id } | Request::Reconcile { invocation_id } => {
            public_invocation(service.result(&source.source, &invocation_id)?)?
        }
        Request::Cancel { invocation_id } => public_invocation(
            (crate::control::ReservationControl { service })
                .cancel_invocation(&source.source, &invocation_id)?,
        )?,
    };
    Ok(json!({"schema":VERSION, "result":value}))
}
fn public_invocation(invocation: Invocation) -> Result<Value, String> {
    let mut value = serde_json::to_value(&invocation).map_err(|e| e.to_string())?;
    let object = value.as_object_mut().ok_or("invalid_public_invocation")?;
    object.remove("request_digest");
    object.remove("request_bytes");
    object.remove("work_digest");
    object.remove("work_bytes");
    object.remove("request_ref");
    object.remove("result_ref");
    object.remove("late_result_ref");
    object.remove("created");
    object.remove("completed");
    Ok(value)
}

fn profile_summary(p: &crate::config::Profile) -> Value {
    let mut value = json!({
        "tag": p.tag,
        "version": p.version,
        "qualified": p.qualified,
        "capabilities": p.capabilities,
        "context_tokens": p.context_tokens,
        "max_input_tokens": p.effective_max_input_tokens(),
        "max_output_tokens": p.max_output_tokens,
    });
    if p.protocols
        .contains(&crate::protocol::Protocol::ChatCompletions)
        && p.backend != crate::config::Backend::Comfyui
    {
        value["inference_service"] = json!({
            "contract": "rack-ai/inference-service/v1",
            "model_alias": crate::service_request::MODEL_ALIAS,
            "protocols": p.protocols,
            "streaming": {"supported": p.streaming, "delivery": "buffered_sse"},
            "tools": {"execution": "client_owned"}
        });
    }
    if p.input_token_preflight {
        value["input_preflight"] = preflight_description(p, None);
    }
    if p.launch.is_some() {
        value["runtime_features"] = runtime_features(p);
    }
    if p.context_reserve_tokens > 0 {
        value["context_reserve_tokens"] = json!(p.context_reserve_tokens);
    }
    if let Some(image_input) = image_input_limits(p) {
        value
            .as_object_mut()
            .expect("profile summary must be an object")
            .insert("image_input".into(), image_input);
    }
    value
}

fn image_input_limits(p: &crate::config::Profile) -> Option<Value> {
    if p.max_images_per_request == 0 || p.max_image_bytes == 0 || p.max_image_pixels == 0 {
        return None;
    }
    Some(json!({
        "max_images_per_request": p.max_images_per_request,
        "max_image_bytes": p.max_image_bytes,
        "max_image_pixels": p.max_image_pixels,
        "accepted_mime_types": p.effective_image_mime_types(),
        "accepted_url_schemes": ["data"]
    }))
}

pub(crate) fn public(d: Demand) -> Result<Value, String> {
    let mut value = serde_json::to_value(&d).map_err(|e| e.to_string())?;
    let object = value.as_object_mut().ok_or("invalid_public_record")?;
    object.remove("profile");
    object.remove("reserve_result");
    object.remove("reservation_closed");
    object.remove("access_key");
    object.remove("backend_activation");
    if d.profile.backend != crate::config::Backend::Comfyui {
        object.insert(
            "gateway_path".into(),
            json!(format!("/scoped/{}/{}/v1", d.id, d.access_key)),
        );
    } else if d.profile.native_media() {
        object.insert("access".into(), crate::native_description::describe(&d)?);
    } else {
        object.insert(
            "access".into(),
            json!({"kind":"managed_image","jobs_path":"/api/media/v1/jobs"}),
        );
    }
    if !d.profile.native_media() {
        object.insert("model".into(), json!(d.profile.model));
    }
    if d.profile.launch.is_some() {
        object.insert("runtime_features".into(), runtime_features(&d.profile));
    }
    if d.profile.context_reserve_tokens > 0 {
        object.insert(
            "context_reserve_tokens".into(),
            json!(d.profile.context_reserve_tokens),
        );
    }
    if d.profile.input_token_preflight {
        object.insert(
            "input_preflight".into(),
            preflight_description(&d.profile, Some(&d)),
        );
    }
    object.insert("profile_version".into(), json!(d.profile.version));
    object.insert("context_tokens".into(), json!(d.profile.context_tokens));
    object.insert(
        "max_input_tokens".into(),
        json!(d.profile.effective_max_input_tokens()),
    );
    object.insert(
        "max_output_tokens".into(),
        json!(d.profile.max_output_tokens),
    );
    object.insert("resources".into(), json!(d.profile.resources));
    if let Some(image_input) = image_input_limits(&d.profile) {
        object.insert("image_input".into(), image_input);
    }
    if let Some(reason) = why_not_ready(&d) {
        object.insert("why_not_ready".into(), json!(reason));
    }
    Ok(value)
}

fn why_not_ready(d: &Demand) -> Option<String> {
    if d.state == DemandState::Ready {
        return None;
    }
    if let Some(reason) = &d.reason {
        return Some(reason.clone());
    }
    Some(
        match d.state {
            DemandState::Unavailable => "unavailable",
            DemandState::Preparing if !d.preflight_done => "starting_preflight",
            DemandState::Preparing if d.process.is_none() => "waiting_for_backend_start",
            DemandState::Preparing if !d.ready_checked => "waiting_for_healthcheck",
            DemandState::Preparing => "waiting_for_group_ready",
            DemandState::Preempting => "preempting_lower_priority_owner",
            DemandState::Preempted => "preempted_by_higher_priority",
            DemandState::Releasing => "releasing",
            DemandState::Released => "released",
            DemandState::Cancelled => "cancelled",
            DemandState::Expired => "expired",
            DemandState::RecoveryRequired => "recovery_required",
            DemandState::Ready => unreachable!(),
        }
        .into(),
    )
}

pub(crate) fn authenticate(
    config: &crate::config::Config,
    headers: &HeaderMap,
) -> Result<crate::config::Source, String> {
    let token = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .unwrap_or("");
    config.authenticate(token)
}

fn preflight_description(p: &crate::config::Profile, demand: Option<&Demand>) -> Value {
    let mut value = json!({"schema":"rack-ai/input-preflight/v1",
        "protocol":"chat_completions", "authentication":"owner_bearer_and_scoped_capability",
        "request":"same_chat_completions_body", "generates_tokens":false,
        "enforcement":"caller_must_check_fits", "media":"unsupported"});
    if p.enforce_input_limits {
        value["enforcement"] = json!("enforced_before_generation");
    }
    if p.native_multimodal_counter() {
        value["counting"] = json!("exact_native_context_positions");
        if p.max_images_per_request > 0 {
            value["media"] = json!("images");
            value["image_roles"] = json!(["user"]);
            value["image_detail"] = json!(["auto"]);
        }
    }
    if let Some(d) = demand {
        value["path"] = json!(format!(
            "/scoped/{}/{}/v1/chat/completions/preflight",
            d.id, d.access_key
        ));
    }
    value
}

fn runtime_features(p: &crate::config::Profile) -> Value {
    let mut value = json!({"protocols":p.protocols,
        "streaming":{"supported":p.streaming,"delivery":"buffered_sse"},
        "tools":{"execution":"client_owned"}});
    if matches!(
        p.backend,
        crate::config::Backend::Strata | crate::config::Backend::Polystrata
    ) {
        value["structured_output"] = json!({"method":"prompt_and_validate",
            "constrained_decoding":false,"with_tools":false});
    }
    value
}
