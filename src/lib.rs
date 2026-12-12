#![forbid(unsafe_code)]
#![recursion_limit = "256"]
//! `refinery` — a coding-agent harness in Rust: a Ratatui terminal UI over a streaming
//! multi-turn agent, native tools whose file access stays inside the workspace, and
//! git-worktree-native swarms whose work lands on the host branch only through a verified
//! merge queue.
//!
//! # Library architecture
//!
//! The harness sits at the crate root: the agent, the terminal, the swarms and the command
//! lines are modules here, so downstream binaries can build custom agent runners on top of
//! the same infrastructure the default binary uses. The CLI (main.rs) is a thin wrapper
//! around this library.
//!
//! # Public API surface
//!
//! The stable public API is:
//! - [`AnyError`] / [`Result`] — crate-wide error aliases
//! - [`AgentLoop`] — the agent harness
//!
//! # Module map
//! - agent: Main interactive event loop, slash commands, and streaming turn state machine.
//! - [`build_info`]: Build-time Git/source identity and on-demand restart-drift provenance.
//! - [`base64`]: Standard base64, the form an image takes in and out of a prompt or an API.
//! - image: Drawing an image: SD-Turbo on this machine, or the provider's image model.
//! - budget: Multi-dimensional turn, token, and USD spend budgets with soft-landing synthesis hooks.
//! - clipboard: An image read from the system clipboard, to go with the next prompt.
//! - [`dotenv`]: `.env.toml` credential discovery and parsing.
//! - [`llm_retry`]: Resilient `CompletionModel` wrapper with `429` rate-limit sleeps, exponential backoff, and structured `serde` error diagnostics.
//! - mcp: Concurrent external MCP server bootstrap and tool registration.
//! - model: Model client construction and token/spend accounting.
//! - models: The models this machine can run, pinned file by file, and which of them are here.
//! - [`vision`]: The small vision model on this machine, asked what a picture holds.
//! - mentions: `@path` in a prompt (the composer's completion and what the model reads) and the `$` shell line.
//! - [`tools`]: Workspace-confined filesystem, structural outline, regex search, and Cargo tools.
//! - tui: Inline Ratatui terminal interface, multiline composer, and scrollback renderer.
//! - loop_lab: Pure Loop Lab schema, fingerprints, summaries, and baseline comparator (no executor).

pub use refinery_base::{AnyError, Result, install_tls_provider};

/// Embedded system prompt guiding the agent's behavior and tool workflow.
pub(crate) static SYSTEM_PROMPT: &str = include_str!("./system.md");
/// The short one, for the model on this machine: seven tools, eight with a vision model beside
/// it, and the rule that a tool result is answered, not asked for again.
pub(crate) static LOCAL_SYSTEM_PROMPT: &str = include_str!("./local_system.md");

pub(crate) use refinery_base::build_info;

pub(crate) mod agent;
pub(crate) use refinery_base::base64;
pub mod bench;
pub(crate) mod budget;
pub(crate) mod catalog;
pub mod cli;
pub(crate) mod clipboard;
pub(crate) mod command_table;
pub(crate) mod decide;
pub(crate) mod doctor;
pub(crate) use refinery_base::dotenv;
pub(crate) mod image;
pub(crate) use refinery_base::keys;
pub(crate) use refinery_base::llm_retry;
pub(crate) mod local;
pub(crate) mod loop_lab;
pub(crate) mod mcp;
pub(crate) use refinery_memory as memory;
pub(crate) mod memory_cli;
pub(crate) mod mentions;
pub(crate) mod model;
pub(crate) mod models;
pub(crate) mod out;
pub(crate) use refinery_base::paths;
#[cfg(test)]
mod prompt_invariant;
pub mod proofpatch;
pub(crate) mod redteam;
#[cfg(test)]
mod skill_invariant;
pub(crate) use tools::session;
pub(crate) mod setup;
pub(crate) mod skills;

pub(crate) mod swarm;
pub(crate) mod swarm_run;
pub(crate) use refinery_tools as tools;
pub(crate) mod tui;
pub(crate) mod vision;
pub(crate) mod wargame;

pub use agent::AgentLoop;
pub mod headless;
pub use memory_cli::run_memory_cli;
pub use wargame::run_wargame_cli;
