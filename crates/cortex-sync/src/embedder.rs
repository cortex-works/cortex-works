//! # cortex-sync — In-Memory Embedder (Phase 2)
//!
//! Wraps `model2vec_rs::model::StaticModel` — the same library used by
//! CortexAST — to produce 256-dim f32 vectors from intent/decision text.
//!
//! ## Design (mirrors CortexAST `vector_store.rs`)
//!
//! * Model is loaded **once** at daemon startup via `StaticModel::from_pretrained`.
//! * The struct is wrapped in `Arc<Embedder>` so it can be shared across threads
//!   without a `Mutex` — `StaticModel::encode_single` takes `&self` (read-only).
//! * The query is prefixed with `"passage: "` to match the retrieval convention
//!   used by potion-retrieval-32M (same as CortexAST embed calls).
//!
//! ## Model
//! Default: `minishlab/potion-retrieval-32M` (512-dim, ~30 MB download, cached
//! in HuggingFace Hub cache `~/.cache/huggingface/hub/`).
//! Override with env var `CORTEXSYNC_MODEL_ID`.

use std::sync::Arc;

use anyhow::{Context, Result};
use model2vec_rs::model::StaticModel;

// ─────────────────────────────────────────────────────────────────────────────
// Constants
// ─────────────────────────────────────────────────────────────────────────────

/// Default HF model ID — matches CortexAST's `config.rs` default.
pub const DEFAULT_MODEL_ID: &str = "minishlab/potion-retrieval-32M";

/// Actual vector dimension for potion-retrieval-32M (512-dim, not 256).
/// Used in debug assertions inside `embed()`.
pub const VECTOR_DIM: usize = 512;

// ─────────────────────────────────────────────────────────────────────────────
// Embedder
// ─────────────────────────────────────────────────────────────────────────────

/// In-memory static embedder backed by `model2vec_rs::StaticModel`.
///
/// Load once at startup with [`Embedder::load`] and share via [`Arc<Embedder>`].
/// `embed()` takes `&self` so concurrent reads are lock-free.
pub struct Embedder {
    model: StaticModel,
    pub model_id: String,
}

impl Embedder {
    /// Load model from HuggingFace Hub (or local cache).
    ///
    /// `model_id` example: `"minishlab/potion-retrieval-32M"`
    pub fn load(model_id: &str) -> Result<Self> {
        let model = StaticModel::from_pretrained(model_id, None, None, None)
            .with_context(|| format!("Failed to load model2vec model '{model_id}'"))?;
        Ok(Self {
            model,
            model_id: model_id.to_string(),
        })
    }

    /// Resolve the model ID: env var `CORTEXSYNC_MODEL_ID` → [`DEFAULT_MODEL_ID`].
    pub fn resolve_model_id() -> String {
        std::env::var("CORTEXSYNC_MODEL_ID")
            .unwrap_or_else(|_| DEFAULT_MODEL_ID.to_string())
    }

    /// Embed `text` and return a 256-dim f32 vector.
    ///
    /// The input is prefixed with `"passage: "` to match the retrieval
    /// conventions of potion-retrieval-32M (same prefix used by CortexAST).
    pub fn embed(&self, text: &str) -> Vec<f32> {
        let doc = format!("passage: {text}");
        let vec = self.model.encode_single(&doc);
        debug_assert_eq!(
            vec.len(),
            VECTOR_DIM,
            "model '{}' returned unexpected dim (got {}, want {VECTOR_DIM})",
            self.model_id,
            vec.len()
        );
        vec
    }

    /// Wrap in `Arc` for cheap clone sharing across watcher threads.
    pub fn shared(self) -> Arc<Self> {
        Arc::new(self)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// Load the real model and verify embed() returns a 256-dim vector with
    /// non-zero values.  This test downloads the model on first run (~30 MB)
    /// and is cached by HuggingFace Hub for subsequent runs.
    #[test]
    fn embedder_produces_256_dim_vector() {
        let embedder = Embedder::load(DEFAULT_MODEL_ID)
            .expect("Failed to load model — check network/HF cache");

        let vec = embedder.embed("The user decided to refactor the parser module.");
        assert_eq!(vec.len(), VECTOR_DIM, "Vector must be exactly 512 dims");
        assert!(
            vec.iter().any(|&v| v != 0.0),
            "Vector must contain at least one non-zero value"
        );
    }

    /// Two different texts must produce different vectors (basic sanity check).
    #[test]
    fn embedder_different_texts_differ() {
        let embedder = Embedder::load(DEFAULT_MODEL_ID).expect("load model");

        let v1 = embedder.embed("cargo build --release success");
        let v2 = embedder.embed("User asked to delete all files immediately");

        let dot: f32 = v1.iter().zip(&v2).map(|(a, b)| a * b).sum();
        let norm1: f32 = v1.iter().map(|v| v * v).sum::<f32>().sqrt();
        let norm2: f32 = v2.iter().map(|v| v * v).sum::<f32>().sqrt();
        let cosine = dot / (norm1 * norm2);

        // They should have < 0.99 cosine similarity (i.e., not identical).
        assert!(
            cosine < 0.99,
            "Different texts should produce distinct vectors (cosine={cosine:.4})"
        );
        println!("  cosine similarity between different texts: {cosine:.4}");
    }

    /// Embedder::shared() wraps in Arc correctly.
    #[test]
    fn embedder_arc_shared() {
        let embedder = Embedder::load(DEFAULT_MODEL_ID)
            .expect("load model")
            .shared();

        let cloned = Arc::clone(&embedder);
        let v1 = embedder.embed("intent text");
        let v2 = cloned.embed("intent text");

        assert_eq!(v1, v2, "Arc clones must produce identical vectors");
    }
}
