//! A tool call leaving for the model, and its result coming back.

use std::time::{Duration, Instant};

use rig::message::{ToolCall, ToolResult};

use crate::turn::ActiveTurn;
use refinery_base::Result;
use refinery_tui::{ActiveTool, FrontEnd, LivePart, Verbosity, format_tool_result_lines};

impl<'a> ActiveTurn<'a> {
	/// A tool call is about to run: commit the live region and put the call on the board.
	pub(super) fn on_tool_call(
		&mut self,
		tool_call: ToolCall,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
	) -> Result<bool> {
		self.flush_live_to_scrollback(tui, verbosity)?;
		self.ui.live = LivePart::None;
		self.retry_attempt = 0;

		let id_str = format!("{}", tool_call.id);
		let name_str = tool_call.function.name.as_ref().to_string();
		self.ui.phase = format!("running {name_str}");
		self.ui.active_tools.push(ActiveTool {
			id: id_str.clone(),
			name: name_str.clone(),
			started_at: Instant::now(),
		});

		let args_val = serde_json::Value::Object(tool_call.function.arguments.clone());
		self.pending_tool_calls.push(tool_call);
		tui.commit_tool_call(&name_str, &args_val, verbosity)?;
		Ok(true)
	}

	/// A tool call came back: take it off the board, and close the batch once nothing is running.
	pub(super) fn on_tool_result(
		&mut self,
		tool_result: ToolResult,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
	) -> Result<bool> {
		self.retry_attempt = 0;
		let call_id_str = format!("{}", tool_result.call);
		let name_str = tool_result.name.as_ref().to_string();
		let is_error = tool_result.is_error;

		let elapsed = self.finish_active_tool(&call_id_str, &name_str);

		let lines = format_tool_result_lines(&tool_result.content);
		self.pending_tool_results.push(tool_result);

		if self.ui.active_tools.is_empty() {
			self.ui.phase = "thinking".to_string();
			self.flush_completed_tool_batch();
		}

		tui.commit_tool_result(&name_str, is_error, elapsed, lines, verbosity)?;
		Ok(true)
	}

	/// Take the tool off the board, by call id when it is known and by name otherwise, and say
	/// how long it ran.
	fn finish_active_tool(&mut self, call_id: &str, name: &str) -> Option<Duration> {
		let position = self
			.ui
			.active_tools
			.iter()
			.position(|tool| tool.id == call_id)
			.or_else(|| {
				self.ui
					.active_tools
					.iter()
					.position(|tool| tool.name == name)
			})?;
		Some(self.ui.active_tools.remove(position).started_at.elapsed())
	}
}
