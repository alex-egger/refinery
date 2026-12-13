#![forbid(unsafe_code)]

//! `refinery` — a coding-agent harness in Rust: a Ratatui terminal UI over a streaming
//! multi-turn agent, native tools whose file access stays inside the workspace, and
//! git-worktree-native swarms whose work lands on the host branch only through a verified
//! merge queue.
//!
//! # Library architecture
//!
//! This package is the application: the command line, and what it starts. The harness itself is
//! eighteen crates under `crates/`, each depending only on the ones below it, and what each is
//! for is in `docs/ARCHITECTURE.md`. A binary that wants the interactive agent takes
//! [`AgentLoop`] from the agent crate and needs nothing from here; what is public here is the
//! command line and the commands, for a binary of its own that starts them.
//!
//! # Public API surface
//!
//! The stable public API is:
//! - [`AnyError`] / [`Result`] — the error aliases, from the base crate
//! - [`AgentLoop`] — the agent harness, from the agent crate
//! - [`cli::run`] — the command line, which every subcommand starts from
//! - [`run_memory_cli`] / [`run_wargame_cli`] — two of the commands, on their own
//!
//! # Module map
//! - [`cli`]: `refinery`'s command line: the state the TUI opens in, every flag on it, and the
//!   commands that keep their own parsers and completions.
//! - `doctor`: `refinery doctor`: what this machine is set up to answer with, and what is missing.
//! - `setup`: `refinery setup`: from nothing to answering, without opening the UI.
//! - `headless`: `refinery swarm`: a short-lived command over the swarm's control facade.
//! - `swarm_run`: `refinery swarm --run <CONVOY_ID>`: one unattended Convoy run, start to finish.
//! - `memory_cli`: `refinery memory`: the notes, the ledger and the sources, from a shell.
//! - `wargame_cli`: `refinery wargame`: the games in the memory file, from a shell.

pub use refinery_base::{AnyError, Result, install_tls_provider};

pub mod cli;
pub(crate) mod doctor;
pub(crate) mod memory_cli;
pub(crate) mod setup;

pub(crate) mod swarm_run;

pub use refinery_agent::AgentLoop;
pub mod headless;
pub use memory_cli::run_memory_cli;
mod wargame_cli;
pub use wargame_cli::run_wargame_cli;
