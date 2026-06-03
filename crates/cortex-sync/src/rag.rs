//! # cortex-sync — Push-Based RAG Interceptor (Phase 52: gRPC client)
//!
//! Provides [`fetch_relevant_memory`] — called inside the `/api/chat/normalize`
//! handler to automatically append relevant long-term memories to every
//! normalized prompt before it reaches the LLM.
//!
//! ## Phase 52 Migration
//!
//! Previously (Phase 50) this module opened its own LanceDB connection AND
//! loaded a separate `potion-base-8M` (256-dim) model — duplicating resources
//! already owned by `cortex-db`'s gRPC server.
//!
//! Now, all embedding and search is delegated to the `CortexStorageClient`
//! gRPC stub (connecting to `[::1]:47477`), which:
//!   - Shares the same model binary already loaded by the Leader process.
//!   - Uses the LanceDB MVCC connection owned exclusively by cortex-db.
//!   - Removes direct `lancedb` and `arrow-array` dependencies from this crate.
//!
//! The public function signature is unchanged — callers in `api.rs` need no
//! modification.

use std::sync::LazyLock;

// ── Proto client stub ─────────────────────────────────────────────────────────

/// Generated protobuf types for the `cortex.storage` gRPC package.
mod cortex_storage {
    tonic::include_proto!("cortex.storage");
}

use cortex_storage::{SearchRequest, cortex_storage_client::CortexStorageClient};

// ── Lazy client ───────────────────────────────────────────────────────────────

const GRPC_ENDPOINT: &str = "http://[::1]:47477";

/// Process-global lazy gRPC channel.
///
/// `connect_lazy()` is synchronous and creates no TCP connection; the actual
/// handshake happens on the first RPC call.  `CortexStorageClient<Channel>`
/// is `Clone` — clone is O(1) and shares the same underlying connection pool.
///
/// This replaces the old `static RAG_MEMORY: LazyLock<Option<RagMemory>>` that
/// embedded a LanceDb connection + a `StaticModel` in this process.
static RAG_CLIENT: LazyLock<CortexStorageClient<tonic::transport::Channel>> = LazyLock::new(|| {
    let channel = lazy_grpc_channel();
    tracing::info!(
        endpoint = GRPC_ENDPOINT,
        "cortex-sync RAG: gRPC client initialized (lazy connect)"
    );
    CortexStorageClient::new(channel)
});

// ── Public API ────────────────────────────────────────────────────────────────

/// Search `cortex_agent_memory` for the top-3 entries relevant to `query`.
///
/// Returns a formatted Markdown block ready to be appended to a normalised
/// prompt, or `None` when:
/// * the gRPC server is unavailable (cortex-db not yet started / thin client), or
/// * no memories pass the distance threshold, or
/// * any transport/timeout error occurs (all errors are swallowed to protect
///   the chat flow — this function must never panic or propagate errors).
pub async fn fetch_relevant_memory(query: &str) -> Option<String> {
    if query.trim().is_empty() {
        return None;
    }

    let mut client = RAG_CLIENT.clone();

    let resp = client
        .semantic_search(SearchRequest {
            query: query.to_string(),
            top_k: 3,
            // gRPC server default applies when 0.0 is passed (threshold = 1.5).
            distance_threshold: 0.0,
        })
        .await
        .map_err(|e| {
            tracing::debug!(
                error = %e,
                "cortex-sync RAG: gRPC semantic_search unavailable — context injection skipped"
            );
        })
        .ok()?;

    let items: Vec<String> = resp
        .into_inner()
        .hits
        .into_iter()
        .filter_map(|h| {
            if h.value.is_empty() {
                return None;
            }
            let trimmed: String = h.value.chars().take(200).collect();
            let suffix = if h.value.chars().count() > 200 {
                "…"
            } else {
                ""
            };
            Some(format!("- {trimmed}{suffix}"))
        })
        .collect();

    if items.is_empty() {
        return None;
    }

    Some(format!(
        "\n\n### 🧠 Auto-Retrieved Context:\n{}",
        items.join("\n")
    ))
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
                .expect("cortex-sync: failed to build Tokio runtime for RAG lazy channel");
            let _guard = runtime.enter();
            tonic::transport::Channel::from_static(GRPC_ENDPOINT).connect_lazy()
        }
    }
}
