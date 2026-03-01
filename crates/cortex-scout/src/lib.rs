pub mod core;
pub mod features;
pub mod history;   // stub — real memory lives in cortex-db
pub mod mcp;
pub mod nlp;
pub mod scraping;
pub mod setup;
pub mod tools;

// ── Unified cortex-mcp dispatch surface ───────────────────────────────────────
// This is the single public interface consumed by cortex-mcp (Phase 3 + 4).
pub mod scout;

// --- Primary core exports ---
pub use core::content_quality;
pub use core::types;
pub use core::types::*;
pub use core::AppState;

// --- Backwards-compatible module paths ---
pub use features::{
    antibot, non_robot_search, proxy_grabber, proxy_manager, visual_scout,
};
pub use mcp::handlers as mcp_handlers;
// stdio removed — cortex-mcp uses its own protocol loop; standalone scout uses bin/scout.rs
pub use mcp::tooling as mcp_tooling;
pub use nlp::{query_rewriter, rerank};
pub use scraping::rust_scraper;
pub use setup as shadow_setup;
pub use tools::{batch_scrape, crawl, deep_research, extract, scrape, search};
