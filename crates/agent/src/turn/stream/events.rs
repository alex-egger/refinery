//! The parts of a response as they start, grow and end: reasoning, answer text, and the
//! arguments of a tool call being written out.

use rig::streaming::{PartKind, StreamEvent};

use crate::turn::ActiveTurn;
use refinery_base::Result;
use refinery_tui::{FrontEnd, LivePart, Verbosity};

impl<'a> ActiveTurn<'a> {
	/// One event of the response stream. `true` when it put something in the scrollback.
	pub(super) fn on_stream_event(
		&mut self,
		ev: StreamEvent,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
	) -> Result<bool> {
		match ev {
			StreamEvent::Start { kind, name, .. } => match kind {
				PartKind::Reasoning => {
					self.flush_completed_tool_batch();
					let committed = self.open_live(
						LivePart::Reasoning {
							text: String::new(),
						},
						|part| matches!(part, LivePart::Reasoning { .. }),
						tui,
						verbosity,
					)?;
					self.ui.phase = "reasoning".to_string();
					Ok(committed)
				}
				PartKind::Text => {
					self.flush_completed_tool_batch();
					let committed = self.open_live(
						LivePart::Text {
							markdown: String::new(),
						},
						|part| matches!(part, LivePart::Text { .. }),
						tui,
						verbosity,
					)?;
					self.ui.phase = "responding".to_string();
					Ok(committed)
				}
				PartKind::ToolCall => {
					self.flush_live_to_scrollback(tui, verbosity)?;
					let tool_name = name
						.map(|n| n.as_ref().to_string())
						.unwrap_or_else(|| "tool_call".to_string());
					self.ui.phase = format!("calling {tool_name}");
					self.ui.live = LivePart::ToolArgs {
						name: tool_name,
						json: String::new(),
					};
					Ok(true)
				}
				_ => Ok(false),
			},
			StreamEvent::Reasoning { text, .. } => self.grow_reasoning(&text, tui, verbosity),
			StreamEvent::Text { text, .. } => self.grow_text(&text, tui, verbosity),
			StreamEvent::Arguments { json, .. } => self.grow_arguments(&json, tui, verbosity),
			StreamEvent::End { .. } => {
				if matches!(self.ui.live, LivePart::ToolArgs { .. }) {
					return Ok(false);
				}
				self.flush_live_to_scrollback(tui, verbosity)?;
				Ok(true)
			}
		}
	}

	/// Reasoning arrived for the current part: open one first when this is the first of it.
	fn grow_reasoning(
		&mut self,
		text: &str,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
	) -> Result<bool> {
		let committed = self.open_live(
			LivePart::Reasoning {
				text: String::new(),
			},
			|part| matches!(part, LivePart::Reasoning { .. }),
			tui,
			verbosity,
		)?;
		self.ui.phase = "reasoning".to_string();
		self.ui.streamed_chars += text.chars().count();
		if let LivePart::Reasoning { text: buf } = &mut self.ui.live {
			buf.push_str(text);
		}
		Ok(committed)
	}

	/// Answer text arrived for the current part: open one first when this is the first of it.
	fn grow_text(
		&mut self,
		text: &str,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
	) -> Result<bool> {
		let committed = self.open_live(
			LivePart::Text {
				markdown: String::new(),
			},
			|part| matches!(part, LivePart::Text { .. }),
			tui,
			verbosity,
		)?;
		self.ui.phase = "responding".to_string();
		self.ui.streamed_chars += text.chars().count();
		self.accumulated_text.push_str(text);
		if let LivePart::Text { markdown } = &mut self.ui.live {
			markdown.push_str(text);
		}
		Ok(committed)
	}

	/// Argument JSON arrived for the tool call being written out: open the part first when this
	/// is the first fragment of it. The tool is not named yet, so it stays generic.
	fn grow_arguments(
		&mut self,
		json: &str,
		tui: &mut dyn FrontEnd,
		verbosity: Verbosity,
	) -> Result<bool> {
		let committed = self.open_live(
			LivePart::ToolArgs {
				name: "tool_call".to_string(),
				json: String::new(),
			},
			|part| matches!(part, LivePart::ToolArgs { .. }),
			tui,
			verbosity,
		)?;
		self.ui.streamed_chars += json.chars().count();
		if let LivePart::ToolArgs { json: buf, .. } = &mut self.ui.live {
			buf.push_str(json);
		}
		Ok(committed)
	}
}
