use crate::types::*;
use rack_ai_application::GenericCapability;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    Vllm,
    LlamaCpp,
    Strata,
    Polystrata,
    Comfyui,
    Chatterbox,
    Ninfer,
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Driver {
    Systemd,
    Docker,
    Fixture,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputTokenCounter {
    NativeMultimodal,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReasoningDefault {
    Disabled,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImageMimeType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "image/gif")]
    Gif,
    #[serde(rename = "image/bmp")]
    Bmp,
}
impl ImageMimeType {
    pub const ALL: &'static [Self] = &[Self::Png, Self::Jpeg, Self::Webp, Self::Gif, Self::Bmp];
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub tag: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    pub backend: Backend,
    pub driver: Driver,
    pub qualified: bool,
    pub evidence: Vec<String>,
    pub capabilities: Vec<GenericCapability>,
    pub context_tokens: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub context_reserve_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<crate::launch_config::Launch>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max_input_tokens: u32,
    #[serde(default = "crate::protocol::default_protocols")]
    pub protocols: Vec<crate::protocol::Protocol>,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub input_token_preflight: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_token_counter: Option<InputTokenCounter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_default: Option<ReasoningDefault>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub enforce_input_limits: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max_images_per_request: u32,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub max_image_bytes: u64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub max_image_pixels: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_mime_types: Option<Vec<ImageMimeType>>,
    pub max_output_tokens: u32,
    pub resources: Vec<String>,
    pub device_mib: BTreeMap<String, u64>,
    pub host_mib: u64,
    pub cpu_percent: u32,
    pub endpoint: String,
    pub executable: PathBuf,
    #[serde(default)]
    pub container_image: Option<String>,
    #[serde(default)]
    pub container_mounts: BTreeMap<PathBuf, String>,
    pub executable_sha256: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub media_config: Option<PathBuf>,
    #[serde(default)]
    pub media_config_sha256: Option<String>,
    #[serde(default)]
    pub media_mode: Option<rack_ai_media::types::Mode>,
    pub artifact: Option<PathBuf>,
    pub artifact_sha256: Option<String>,
    #[serde(default = "artifact_timeout")]
    pub artifact_verify_seconds: u64,
    pub startup_seconds: u64,
    pub drain_seconds: u64,
    pub stop_seconds: u64,
    pub inference_seconds: u64,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub source: String,
    pub token_sha256: String,
    #[serde(default)]
    pub qualification: bool,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub uuid: String,
    pub capacity_mib: u64,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub interaction_diagnostics: crate::interaction_diagnostics::Limits,
    #[serde(default)]
    pub workspace: Option<crate::work_payload::WorkspaceConfig>,
    pub schema: String,
    pub listen: String,
    pub authority_root: PathBuf,
    pub fixture_mode: bool,
    pub max_ttl_seconds: u64,
    #[serde(default = "crate::idle::default_seconds")]
    pub idle_timeout_seconds: u64,
    #[serde(default)]
    pub limits: crate::capacity::Limits,
    pub devices: BTreeMap<String, Device>,
    pub host_capacity_mib: u64,
    pub sources: Vec<Source>,
    pub profiles: Vec<Profile>,
}
impl Config {
    pub fn load(path: &std::path::Path) -> Result<Self, String> {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(path)
            .map_err(|e| e.to_string())?
            .permissions()
            .mode()
            & 0o077
            != 0
        {
            return Err("administrator configuration must be mode 0600".into());
        }
        let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let config: Self = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        crate::validation::validate(&config)?;
        Ok(config)
    }
    pub fn authenticate(&self, token: &str) -> Result<Source, String> {
        use subtle::ConstantTimeEq;
        let hash = digest(token.as_bytes());
        self.sources
            .iter()
            .find(|s| bool::from(s.token_sha256.as_bytes().ct_eq(hash.as_bytes())))
            .cloned()
            .ok_or_else(|| "unauthorized".into())
    }
}

fn artifact_timeout() -> u64 {
    900
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

impl Profile {
    pub fn effective_image_mime_types(&self) -> &[ImageMimeType] {
        self.image_mime_types
            .as_deref()
            .unwrap_or(ImageMimeType::ALL)
    }

    pub fn native_multimodal_counter(&self) -> bool {
        self.input_token_counter == Some(InputTokenCounter::NativeMultimodal)
    }

    pub fn effective_max_input_tokens(&self) -> u32 {
        if self.max_input_tokens == 0 {
            self.context_tokens.saturating_sub(self.max_output_tokens)
        } else {
            self.max_input_tokens
        }
    }

    pub fn native_media(&self) -> bool {
        self.backend == Backend::Comfyui
            && self
                .media_mode
                .unwrap_or(rack_ai_media::types::Mode::Interactive)
                == rack_ai_media::types::Mode::Interactive
    }
}

// Legacy source policy fields deserialize only for migration.
