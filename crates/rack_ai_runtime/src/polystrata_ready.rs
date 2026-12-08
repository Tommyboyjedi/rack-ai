//! Verify the upstream PolyStrata service through its private status endpoints.
use crate::{
    config::{Config, Driver, Profile},
    process,
    protocol::Protocol,
    strata_ready,
    types::Demand,
};
use rack_ai_media::command::run;
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize)]
struct Placement {
    gpu: Vec<u32>,
    gpu_order: String,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

pub(crate) fn validate_profile(profile: &Profile) -> Result<(), String> {
    let config = config_path(profile)?;
    let pinned = profile
        .launch
        .as_ref()
        .is_some_and(|launch| launch.file_pins.iter().any(|pin| pin.path == config));
    if profile.driver != Driver::Systemd
        || profile.protocols != [Protocol::ChatCompletions]
        || profile.max_images_per_request != 0
        || !pinned
        || !profile.args.iter().any(|arg| arg == "--offline")
        || profile
            .args
            .iter()
            .any(|arg| arg == "--gpu" || arg.starts_with("--gpu="))
    {
        return Err("polystrata requires a pinned offline text-only systemd launch".into());
    }
    Ok(())
}

fn config_path(profile: &Profile) -> Result<&Path, String> {
    let mut paths = profile.args.windows(2).filter(|pair| pair[0] == "--config");
    let path = paths.next().ok_or("polystrata_config_missing")?;
    if paths.next().is_some() {
        return Err("polystrata_config_ambiguous".into());
    }
    Ok(Path::new(&path[1]))
}

pub(crate) fn verify_gpu_mapping(config: &Config, profile: &Profile) -> Result<(), String> {
    let bytes = std::fs::read(config_path(profile)?).map_err(|_| "polystrata_config_unreadable")?;
    let placement: Placement =
        serde_json::from_slice(&bytes).map_err(|_| "polystrata_gpu_config_invalid")?;
    let inventory = run(
        "nvidia-smi",
        &["--query-gpu=index,uuid", "--format=csv,noheader"],
    )?;
    let expected: Vec<_> = profile
        .resources
        .iter()
        .map(|id| config.devices[id].uuid.as_str())
        .collect();
    check_mapping(&placement, (&inventory, &expected))
}

fn check_mapping(placement: &Placement, inventory: (&str, &[&str])) -> Result<(), String> {
    let (inventory, expected) = inventory;
    let devices: BTreeMap<_, _> = inventory
        .lines()
        .filter_map(|line| {
            let (index, uuid) = line.split_once(',')?;
            Some((index.trim().parse::<u32>().ok()?, uuid.trim()))
        })
        .collect();
    let configured: Option<Vec<_>> = placement
        .gpu
        .iter()
        .map(|id| devices.get(id).copied())
        .collect();
    if placement.gpu_order != "as_given"
        || [
            "CUDA_VISIBLE_DEVICES",
            "CUDA_DEVICE_ORDER",
            "NVIDIA_VISIBLE_DEVICES",
        ]
        .iter()
        .any(|key| placement.env.contains_key(*key))
        || configured.as_deref() != Some(expected)
    {
        return Err("polystrata_gpu_grant_mismatch".into());
    }
    Ok(())
}

pub(crate) fn ready(config: &Config, demand: &Demand) -> Result<(), String> {
    let parent = demand
        .process
        .as_ref()
        .ok_or("activation_process_missing")?;
    process::endpoint_owned(parent, &demand.profile)?;
    let client = strata_ready::status_client()?;
    let endpoint = &demand.profile.endpoint;
    let health = strata_ready::read(&client, (endpoint, "/health"))?;
    let status = strata_ready::read(&client, (endpoint, "/v1/status"))?;
    verify_status(&demand.profile, (&health, &status))?;
    crate::launch_identity::devices(config, demand)?;
    process::endpoint_owned(parent, &demand.profile)
}

fn verify_status(profile: &Profile, evidence: (&Value, &Value)) -> Result<(), String> {
    let (health, status) = evidence;
    if health["status"] != "ok"
        || health["service"] != "strata"
        || health["loaded"] != true
        || health["images"] != false
        || health["model"].as_str() != Some(&profile.model)
        || health["max_context"].as_u64() != Some(u64::from(profile.context_tokens))
        || status["loaded"] != true
        || status["model"].as_str() != Some(&profile.model)
        || status["context"]["max_positions"].as_u64() != Some(u64::from(profile.context_tokens))
        || status["concurrency"]["serving"].as_u64() != Some(1)
        || status["vision"]["enabled"] != false
    {
        return Err("polystrata_loaded_model_context_mismatch".into());
    }
    Ok(())
}

pub(crate) fn idle(config: &Config, demand: &Demand) -> Result<bool, String> {
    let _guard = rack_ai_infrastructure::endpoint_fence::managed_read_guard(
        &config.authority_root,
        &demand.profile.endpoint,
    )?;
    ready(config, demand)?;
    let parent = demand
        .process
        .as_ref()
        .ok_or("activation_process_missing")?;
    let client = strata_ready::status_client()?;
    let endpoint = &demand.profile.endpoint;
    let slots = strata_ready::read(&client, (endpoint, "/slots"))?;
    let status = strata_ready::read(&client, (endpoint, "/v1/status"))?;
    process::endpoint_owned(parent, &demand.profile)?;
    Ok(strata_ready::engine_idle(&slots, &status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readiness_requires_loaded_model_context_and_one_text_slot() {
        let profile: Profile = serde_json::from_str(include_str!(
            "../../../config/runtime/profiles/deep-brain.json"
        ))
        .unwrap();
        let health = serde_json::json!({
            "status": "ok", "service": "strata", "loaded": true, "images": false,
            "model": profile.model, "max_context": profile.context_tokens
        });
        let status = serde_json::json!({
            "loaded": true, "model": profile.model, "vision": {"enabled": false},
            "context": {"max_positions": profile.context_tokens}, "concurrency": {"serving": 1}
        });
        assert!(validate_profile(&profile).is_ok());
        assert!(verify_status(&profile, (&health, &status)).is_ok());
        for (pointer, value) in [
            ("/loaded", Value::Bool(false)),
            ("/model", Value::String("other-model".into())),
            ("/context/max_positions", Value::from(65536)),
            ("/concurrency/serving", Value::from(2)),
            ("/vision/enabled", Value::Bool(true)),
        ] {
            let mut wrong = status.clone();
            *wrong.pointer_mut(pointer).unwrap() = value;
            assert!(
                verify_status(&profile, (&health, &wrong)).is_err(),
                "{pointer}"
            );
        }
    }

    #[test]
    fn launch_gpu_indices_must_match_ordered_grant_uuids() {
        let inventory = "0, GPU-first\n1, GPU-other\n2, GPU-second\n";
        let grant = ["GPU-first", "GPU-second"];
        let mut placement = Placement {
            gpu: vec![0, 2],
            gpu_order: "as_given".into(),
            env: BTreeMap::new(),
        };
        assert!(check_mapping(&placement, (inventory, &grant)).is_ok());
        placement.gpu = vec![2, 0];
        assert!(check_mapping(&placement, (inventory, &grant)).is_err());
        placement.gpu = vec![0, 1];
        assert!(check_mapping(&placement, (inventory, &grant)).is_err());
        placement.gpu = vec![0, 2];
        placement
            .env
            .insert("CUDA_VISIBLE_DEVICES".into(), "1".into());
        assert!(check_mapping(&placement, (inventory, &grant)).is_err());
    }
}
