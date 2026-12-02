#![recursion_limit = "256"]
//! `loop-engineering` — a recursive, self-improving code generation agent harness.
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
