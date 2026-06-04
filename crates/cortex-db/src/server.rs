use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let addr: std::net::SocketAddr = cortex_db::grpc_server::GRPC_ADDR.parse()?;
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    ctrlc_handler(shutdown_tx);

    cortex_db::grpc_server::start_server(addr, shutdown_rx).await
}

fn ctrlc_handler(tx: tokio::sync::oneshot::Sender<()>) {
    tokio::spawn(async move {
        tokio::signal::ctrl_c().await.ok();
        let _ = tx.send(());
    });
}
