//! # cortex-act — library surface
//!
//! Exposes the full `act` module tree so `cortex-mcp` (and tests) can call
//! `cortex_act::act::dispatch::execute_single(name, args)` directly without
//! going through the stdio MCP loop.
//!
//! The standalone binary (`src/main.rs`) is still available via
//! `cargo run -p cortex-act --features standalone`.

pub mod act;
