//! The autonomy envelope a task hands its children, and its default.

use serde::{Deserialize, Serialize};

use crate::loop_v1::base::MAX_SWARM_DEPTH_CEILING;

/// Delegation limits inherited by child tasks.
///
/// The serde/legacy default is neutral (`max_depth` at the hard ceiling, delegation allowed, no
/// turn cap) so an old snapshot never silently narrows a freshly configured swarm. `max_turns`
/// `None` means "no envelope turn cap"; `Some(0)` is a distinct value rejected later at launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutonomyEnvelope {
	pub max_depth: usize,
	pub may_delegate: bool,
	pub max_turns: Option<usize>,
}

impl Default for AutonomyEnvelope {
	fn default() -> Self {
		Self {
			max_depth: MAX_SWARM_DEPTH_CEILING,
			may_delegate: true,
			max_turns: None,
		}
	}
}
