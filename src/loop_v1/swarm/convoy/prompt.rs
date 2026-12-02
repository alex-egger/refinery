//! Contextualized prompt composition for Convoy tasks.
//!
//! This is a thin integration wrapper: packet construction, normalization, and bounded rendering
//! live in [`super::super::task_packet`], and the machine-readable result contract is shared
//! with [`super::super::worker_result`].

use crate::loop_v1::swarm::task_packet::compile_task_packet_prompt;

use super::types::{Convoy, ConvoyTask};

/// Compose the bounded contextualized prompt for `task`, including Convoy identity/goal,
/// `touch_paths`, acceptance filter, lead contract, upstream artifact context, task instructions,
/// and the single Worker Result Contract section.
pub fn compose_convoy_task_prompt(convoy: &Convoy, task: &ConvoyTask) -> String {
	compile_task_packet_prompt(convoy, task)
}
