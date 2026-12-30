use pp_server::{store::FilesystemStore, Server};
use std::{env, path::PathBuf, time::Duration};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Initialize tracing
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "pp_server=info,tower_http=debug".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    // Create storage directory
    let storage_path = PathBuf::from(env::var("PP_DOCUMENTS").unwrap_or("./documents".into()));
    tokio::fs::create_dir_all(&storage_path).await?;

    // Create filesystem store
    let store = FilesystemStore::new(storage_path.clone());

    // Create server with 30-second persistence interval
    let server = Server::new(store, Duration::from_secs(30));

    // Port 0 picks a free port, hence reading the address back
    let addr = env::var("PP_ADDR").unwrap_or("127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let addr = listener.local_addr()?;
    println!("listening on {addr}");
    println!("Documents are read from {}", storage_path.display());
    println!("WebSocket endpoint: ws://{addr}/documents/:doc_id");
    println!("Health check: http://{addr}/health");

    server.serve(listener).await
}
