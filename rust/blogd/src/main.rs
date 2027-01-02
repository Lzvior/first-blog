use blogd::api::router;
use blogd::config::Config;
use blogd::settings::load_saved_settings;
use blogd::state::AppState;
use std::net::SocketAddr;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("[blogd] 启动失败: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut config = Config::from_env()?;
    config.content = load_saved_settings(config.content).await;
    let host = config.host.clone();
    let port = config.port;
    let ui_dir = config.ui_dir.clone();
    let state = AppState::new(config)?;
    let app = router(state);
    let address = format!("{host}:{port}");
    let listener = TcpListener::bind(&address).await?;
    println!(
        "[blogd] listening on http://{address} (UI: {})",
        ui_dir.display()
    );
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
