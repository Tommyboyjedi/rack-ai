use rack_ai_runtime::{api, config::Config, service::Service};
use std::sync::Arc;

enum Operation {
    Run,
    Validate,
    RetireHistory,
}

#[tokio::main]
async fn main() -> Result<(), String> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    if arguments
        .first()
        .is_some_and(|arg| arg == "__sandbox-tcp-bridge")
    {
        return rack_ai_infrastructure::sandbox_tcp_bridge::run_from_args(&arguments[1..])
            .map(|_| ());
    }
    let (path, operation) = match arguments.as_slice() {
        [path] => (path, Operation::Run),
        [operation, path] if operation == "validate" => (path, Operation::Validate),
        [operation, path] if operation == "retire-history" => (path, Operation::RetireHistory),
        _ => {
            return Err(
                "usage: rack_ai_runtime [validate|retire-history] ADMIN_CONFIG.json".into(),
            );
        }
    };
    let config = Config::load(std::path::Path::new(path))?;
    match operation {
        Operation::Validate => {
            println!("RUNTIME_CONFIG_VALID");
            return Ok(());
        }
        Operation::RetireHistory => {
            let _receiver = receiver_lock(&config)?;
            let report = Service::new(config).retire_history_once()?;
            println!(
                "HISTORY_RETIREMENT archived_invocations={} archived_reservations={} expired_archives={}",
                report.archived_invocations, report.archived_reservations, report.expired_archives
            );
            return Ok(());
        }
        Operation::Run => {}
    }
    let listener = tokio::net::TcpListener::bind(&config.listen)
        .await
        .map_err(|e| e.to_string())?;
    let _receiver = receiver_lock(&config)?;
    let service = Arc::new(Service::new(config));
    service.recover()?;
    start_lock_measurement(&service)?;
    let supervisor = rack_ai_runtime::supervisor::Supervisor {
        service: Arc::clone(&service),
    };
    std::thread::spawn(move || {
        loop {
            if let Err(e) = supervisor.tick() {
                eprintln!("authority tick failed: {e}");
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
    let workspace_recovery = rack_ai_runtime::workspace_recovery::Monitor {
        service: Arc::clone(&service),
    };
    std::thread::spawn(move || {
        workspace_recovery.run_forever();
    });
    axum::serve(listener, api::router(service))
        .await
        .map_err(|e| e.to_string())
}

fn receiver_lock(config: &Config) -> Result<std::fs::File, String> {
    rack_ai_infrastructure::resource_reservations::bounded_lock(
        &config.authority_root.join("receiver.lock"),
    )
}

#[cfg(unix)]
fn start_lock_measurement(service: &Arc<Service>) -> Result<(), String> {
    use tokio::signal::unix::{SignalKind, signal};

    let Some(path) = std::env::var_os("RACK_AI_AUTHORITY_LOCK_METRICS_FILE") else {
        return Ok(());
    };
    let path = std::path::PathBuf::from(path);
    if !path.is_absolute() {
        return Err("authority lock metrics path must be absolute".into());
    }
    let mut requests = signal(SignalKind::user_defined1()).map_err(|error| error.to_string())?;
    let service = Arc::clone(service);
    tokio::spawn(async move {
        while requests.recv().await.is_some() {
            let path = path.clone();
            let metrics = service.authority.lock_metrics();
            let result = tokio::task::spawn_blocking(move || {
                rack_ai_application::durable_file::atomic_write_private(&path, &metrics.to_string())
            })
            .await;
            if let Err(error) = result
                .map_err(|error| error.to_string())
                .and_then(|result| result)
            {
                eprintln!("authority lock metrics write failed: {error}");
            }
        }
    });
    Ok(())
}

#[cfg(not(unix))]
fn start_lock_measurement(_: &Arc<Service>) -> Result<(), String> {
    Ok(())
}
