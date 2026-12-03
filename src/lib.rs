#![recursion_limit = "256"]
//! `refinery` — a coding-agent harness in Rust: a Ratatui terminal UI over a streaming
//! multi-turn agent, workspace-sandboxed native tools, and git-worktree-native swarms whose
//! work lands on the host branch only through a verified merge queue.
//!
//! # Library architecture
//!
//! This crate exposes `loop_v1` as a public library module so downstream binaries
//! can build custom agent runners on top of the same infrastructure the default
//! binary uses. The CLI ([`main.rs`]) is a thin wrapper around this library.
//!
//! # Public API surface
//!
//! The stable public API is:
//! - [`AnyError`] / [`Result`] — crate-wide error aliases
//! - [`loop_v1`] — the agent harness subsystem

/// Crate-wide boxed error type.
pub type AnyError = Box<dyn std::error::Error + Send + Sync>;
/// Crate-wide result type.
pub type Result<T> = std::result::Result<T, AnyError>;

pub mod loop_v1;

/// Make `ring` the process-wide rustls cryptography provider. The crate builds its TLS on
/// `ring` (see `Cargo.toml`), and every HTTP client, rig's included, needs the provider
/// installed before it is built. Idempotent; `main` calls it, and so does every place that
/// builds a client.
pub fn install_tls_provider() {
	let _ = rustls::crypto::ring::default_provider().install_default();
}
