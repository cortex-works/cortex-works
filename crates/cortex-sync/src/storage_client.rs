use std::sync::LazyLock;

pub mod proto {
    tonic::include_proto!("cortex.storage");
}

use proto::cortex_storage_client::CortexStorageClient;

const GRPC_ENDPOINT: &str = "http://[::1]:47477";

static STORAGE_CLIENT: LazyLock<CortexStorageClient<tonic::transport::Channel>> =
    LazyLock::new(|| {
        let channel = lazy_grpc_channel();
        CortexStorageClient::new(channel)
    });

pub fn client() -> CortexStorageClient<tonic::transport::Channel> {
    STORAGE_CLIENT.clone()
}

pub fn run_async<F>(future: F) -> F::Output
where
    F: std::future::Future,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(future)),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("cortex-sync: failed to build Tokio runtime for storage client")
            .block_on(future),
    }
}

fn lazy_grpc_channel() -> tonic::transport::Channel {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            let _guard = handle.enter();
            tonic::transport::Channel::from_static(GRPC_ENDPOINT).connect_lazy()
        }
        Err(_) => {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("cortex-sync: failed to build Tokio runtime for lazy gRPC channel");
            let _guard = runtime.enter();
            tonic::transport::Channel::from_static(GRPC_ENDPOINT).connect_lazy()
        }
    }
}
