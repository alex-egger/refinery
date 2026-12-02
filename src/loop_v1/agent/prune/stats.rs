//! Telemetry metrics produced by a pruning pass and their human-readable summary.

/// Telemetry metrics produced by a context pruning pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PruneStats {
	pub tool_results_inspected: usize,
	pub tool_results_pruned: usize,
	pub tool_calls_pruned: usize,
	pub assistant_msgs_compressed: usize,
	pub chars_saved: usize,
	pub estimated_tokens_saved: usize,
}

impl PruneStats {
	pub fn is_empty(&self) -> bool {
		self.tool_results_pruned == 0
			&& self.tool_calls_pruned == 0
			&& self.assistant_msgs_compressed == 0
	}

	pub fn summary(&self) -> String {
		if self.is_empty() {
			"no tool data required pruning".to_string()
		} else if self.assistant_msgs_compressed == 0 {
			if self.tool_calls_pruned == 0 {
				format!(
					"pruned {} tool result(s) (saved {} chars, ~{} tokens)",
					self.tool_results_pruned, self.chars_saved, self.estimated_tokens_saved
				)
			} else {
				format!(
					"pruned {} tool result(s) and {} call argument(s) (saved {} chars, ~{} tokens)",
					self.tool_results_pruned,
					self.tool_calls_pruned,
					self.chars_saved,
					self.estimated_tokens_saved
				)
			}
		} else if self.tool_results_pruned == 0 && self.tool_calls_pruned == 0 {
			format!(
				"pruned {} assistant turn(s) (saved {} chars, ~{} tokens)",
				self.assistant_msgs_compressed, self.chars_saved, self.estimated_tokens_saved
			)
		} else if self.tool_calls_pruned == 0 {
			format!(
				"pruned {} tool result(s) and {} assistant turn(s) (saved {} chars, ~{} tokens)",
				self.tool_results_pruned,
				self.assistant_msgs_compressed,
				self.chars_saved,
				self.estimated_tokens_saved
			)
		} else {
			format!(
				"pruned {} tool result(s), {} call argument(s) and {} assistant turn(s) (saved {} chars, ~{} tokens)",
				self.tool_results_pruned,
				self.tool_calls_pruned,
				self.assistant_msgs_compressed,
				self.chars_saved,
				self.estimated_tokens_saved
			)
		}
	}
}
