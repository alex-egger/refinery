//! Startup card (`BootState`) and the welcome card that outlives it.
//!
//! Submodules:
//! - [`banner`]: Permanent scrollback welcome card and shared box-drawing frame helpers.

mod banner;

pub(crate) use banner::build_welcome_banner_lines;
use banner::{build_bottom_border, build_top_border, frame_row, status_item_spans};

use std::time::Duration;

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use super::{
	state::{SPINNER_FRAMES, format_duration},
	theme::{
		ACCENT_OK, ACCENT_WARN, BORDER_DIM, BRAND_CYAN, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM,
		TEXT_MUTED, smooth_progress_bar,
	},
};
use crate::loop_v1::mcp::{McpBootEvent, McpServerSpec};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Widest the startup card gets, in columns.
const MAX_CARD_WIDTH: usize = 82;

#[derive(Debug, Clone)]
enum McpSlotState {
	Connecting,
	Ready {
		tool_count: usize,
		elapsed: Duration,
	},
	Failed {
		elapsed: Duration,
	},
}

#[derive(Debug, Clone)]
struct McpSlot {
	name: String,
	state: McpSlotState,
}

/// Live UI state for the startup card shown while the agent initializes.
pub(crate) struct BootState {
	model: String,
	workspace: String,
	mcp_slots: Vec<McpSlot>,
	display_progress: f32,
	agent_ready: bool,
	ready_hold_ticks: usize,
}

impl BootState {
	pub fn new(model: String, workspace: String, specs: &[McpServerSpec]) -> Self {
		let mcp_slots = specs
			.iter()
			.map(|s| McpSlot {
				name: s.name.to_string(),
				state: McpSlotState::Connecting,
			})
			.collect();

		Self {
			model,
			workspace,
			mcp_slots,
			display_progress: 0.14,
			agent_ready: false,
			ready_hold_ticks: 0,
		}
	}

	/// Apply a live [`McpBootEvent`] received from concurrent MCP startup tasks.
	pub fn apply_event(&mut self, ev: McpBootEvent) {
		match ev {
			McpBootEvent::Ready {
				name,
				tool_count,
				elapsed,
			} => {
				if let Some(slot) = self.mcp_slots.iter_mut().find(|s| s.name == name) {
					slot.state = McpSlotState::Ready {
						tool_count,
						elapsed,
					};
				}
			}
			McpBootEvent::Failed { name, elapsed } => {
				if let Some(slot) = self.mcp_slots.iter_mut().find(|s| s.name == name) {
					slot.state = McpSlotState::Failed { elapsed };
				}
			}
		}
	}

	/// Mark the backend `AgentLoop` initialization future as finished.
	pub fn mark_agent_ready(&mut self) {
		self.agent_ready = true;
	}

	/// Advance smooth progress interpolation by one animation tick (~33ms).
	pub fn step(&mut self) {
		let target = if self.agent_ready {
			1.0
		} else if self.mcp_slots.is_empty() {
			0.85
		} else {
			let resolved = self
				.mcp_slots
				.iter()
				.filter(|s| !matches!(s.state, McpSlotState::Connecting))
				.count();
			0.28 + 0.64 * (resolved as f32 / self.mcp_slots.len() as f32)
		};

		let speed = if self.agent_ready { 0.34 } else { 0.18 };
		self.display_progress += (target - self.display_progress) * speed;
		if (target - self.display_progress).abs() < 0.008 {
			self.display_progress = target;
		}

		if self.agent_ready && self.display_progress >= 0.99 {
			self.display_progress = 1.0;
			self.ready_hold_ticks += 1;
		}
	}

	/// Returns `true` once `AgentLoop` is initialized and the completion sweep has landed.
	pub fn is_complete(&self) -> bool {
		self.agent_ready && self.ready_hold_ticks >= 4
	}

	/// Lines for the card at this `tick`, centred vertically in a viewport `area_height` rows tall.
	pub fn render_lines(
		&self,
		area_width: u16,
		area_height: u16,
		tick: usize,
		elapsed: Duration,
	) -> Vec<Line<'static>> {
		let finished = self.display_progress >= 0.999;

		let lines = if area_height < 10 || area_width < 52 {
			self.render_compact_lines(area_width, tick, elapsed, finished)
		} else {
			self.render_card_lines(area_width, tick, elapsed, finished)
		};

		let pad = (usize::from(area_height).saturating_sub(lines.len())) / 2;
		std::iter::repeat_n(Line::default(), pad)
			.chain(lines)
			.collect()
	}

	/// The same frame as the welcome card: what is loading, then a progress bar.
	fn render_card_lines(
		&self,
		area_width: u16,
		tick: usize,
		elapsed: Duration,
		finished: bool,
	) -> Vec<Line<'static>> {
		let box_w = usize::from(area_width).min(MAX_CARD_WIDTH);
		let inner_w = box_w.saturating_sub(4);
		let accent = Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD);
		let label = |name: &str| {
			Span::styled(format!("   {name:<10} "), Style::default().fg(TEXT_DIM))
		};
		let blank = || frame_row(vec![Span::raw(" ")], inner_w, BORDER_DIM);

		let mut out = vec![
			build_top_border(box_w, BORDER_DIM),
			frame_row(
				vec![
					Span::styled("❯ ", accent),
					Span::styled(
						"refinery",
						Style::default()
							.fg(TEXT_BRIGHT)
							.add_modifier(Modifier::BOLD),
					),
					Span::styled(format!(" v{VERSION}"), Style::default().fg(TEXT_MUTED)),
				],
				inner_w,
				BORDER_DIM,
			),
			blank(),
			frame_row(
				vec![
					label("model"),
					Span::styled(self.model.clone(), Style::default().fg(TEXT_BODY)),
				],
				inner_w,
				BORDER_DIM,
			),
			frame_row(
				vec![
					label("workspace"),
					Span::styled(self.workspace.clone(), Style::default().fg(TEXT_BODY)),
				],
				inner_w,
				BORDER_DIM,
			),
		];

		let spinner = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
		for slot in &self.mcp_slots {
			let name = format!("mcp :: {}", slot.name);
			let (icon, color, detail, timing) = match &slot.state {
				McpSlotState::Connecting => (
					spinner,
					BRAND_CYAN,
					"spawning stdio server & discovering tools…".to_string(),
					Some(format_duration(elapsed)),
				),
				McpSlotState::Ready {
					tool_count,
					elapsed: d,
				} => (
					"✓",
					ACCENT_OK,
					format!("{tool_count} tools registered"),
					Some(format_duration(*d)),
				),
				McpSlotState::Failed { elapsed: d } => (
					"▲",
					ACCENT_WARN,
					"unavailable (continuing without server)".to_string(),
					Some(format_duration(*d)),
				),
			};
			out.push(frame_row(
				status_item_spans(icon, color, &name, &detail, timing),
				inner_w,
				BORDER_DIM,
			));
		}

		out.push(blank());

		let pct = (self.display_progress * 100.0).round() as u8;
		let state_label = if finished { "ready" } else { "initializing" };
		let right_meta = format!(" {pct:>3}% · {state_label} · {}", format_duration(elapsed));
		let bar_w = inner_w
			.saturating_sub(4 + right_meta.chars().count())
			.max(8);

		let mut progress = vec![Span::raw("   ")];
		progress.extend(smooth_progress_bar(bar_w, self.display_progress));
		progress.push(Span::styled(
			format!(" {pct:>3}%"),
			Style::default()
				.fg(TEXT_BRIGHT)
				.add_modifier(Modifier::BOLD),
		));
		progress.push(Span::styled(" · ", Style::default().fg(TEXT_DIM)));
		progress.push(Span::styled(
			state_label,
			Style::default()
				.fg(if finished { ACCENT_OK } else { BRAND_CYAN })
				.add_modifier(Modifier::BOLD),
		));
		progress.push(Span::styled(
			format!(" · {}", format_duration(elapsed)),
			Style::default().fg(TEXT_DIM),
		));
		out.push(frame_row(progress, inner_w, BORDER_DIM));

		out.push(blank());
		out.push(build_bottom_border(box_w, BORDER_DIM));
		out
	}

	/// Two plain rows for a viewport too small to hold the card.
	fn render_compact_lines(
		&self,
		area_width: u16,
		tick: usize,
		elapsed: Duration,
		finished: bool,
	) -> Vec<Line<'static>> {
		let icon = if finished {
			"✓"
		} else {
			SPINNER_FRAMES[tick % SPINNER_FRAMES.len()]
		};
		let pct = (self.display_progress * 100.0).round() as u8;

		let mut lines = vec![Line::from(vec![
			Span::raw(" "),
			Span::styled(
				format!("{icon} "),
				Style::default()
					.fg(if finished { ACCENT_OK } else { BRAND_CYAN })
					.add_modifier(Modifier::BOLD),
			),
			Span::styled(
				"refinery",
				Style::default()
					.fg(TEXT_BRIGHT)
					.add_modifier(Modifier::BOLD),
			),
			Span::styled(
				format!(" · {pct}% · {}", format_duration(elapsed)),
				Style::default().fg(TEXT_MUTED),
			),
		])];

		if area_width >= 24 {
			let bar_w = usize::from(area_width)
				.saturating_sub(4)
				.clamp(8, 48)
				.min(usize::from(area_width.saturating_sub(3)))
				.max(4);
			let mut bar_line = vec![Span::raw("   ")];
			bar_line.extend(smooth_progress_bar(bar_w, self.display_progress));
			lines.push(Line::from(bar_line));
		}

		lines
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const SAMPLE_SPECS: &[McpServerSpec] = &[
		McpServerSpec::new_static("ddgs", "ddgs mcp"),
		McpServerSpec::new_static("time", "uvx mcp-server-time"),
	];

	#[test]
	fn startup_card_keeps_its_frame_and_reaches_completion() {
		let mut boot = BootState::new(
			"moonshotai/kimi-k3.1-pro".to_string(),
			"refinery".to_string(),
			SAMPLE_SPECS,
		);
		boot.apply_event(McpBootEvent::Ready {
			name: "ddgs".to_string(),
			tool_count: 5,
			elapsed: Duration::from_millis(120),
		});

		let lines = boot.render_lines(90, 16, 5, Duration::from_millis(200));
		let drawn: Vec<&Line> = lines.iter().filter(|l| l.width() > 0).collect();
		assert_eq!(drawn.len(), 11);
		assert!(drawn.iter().all(|l| l.width() == 82));
		assert!(drawn[0].to_string().starts_with('╭'));
		assert!(drawn.last().unwrap().to_string().ends_with('╯'));
		assert!(drawn[1].to_string().contains("refinery"));
		assert!(
			drawn
				.iter()
				.any(|l| l.to_string().contains("5 tools registered"))
		);

		boot.mark_agent_ready();
		for _ in 0..30 {
			boot.step();
		}
		assert!(boot.is_complete());
	}

	#[test]
	fn welcome_card_keeps_exact_box_alignment_across_widths() {
		for width in [60u16, 80, 120] {
			let lines = build_welcome_banner_lines(
				width,
				"refinery",
				"moonshotai/kimi-k3.1-pro",
				12,
				17,
				&[("ddgs".to_string(), 5)],
				&["mcp :: time failed to start".to_string()],
				Duration::from_millis(340),
			);
			let expected_w = (width as usize).clamp(40, 86);
			for line in &lines[..lines.len() - 2] {
				assert_eq!(line.width(), expected_w);
			}
			assert!(lines[lines.len() - 2].to_string().starts_with("▲ "));
			assert_eq!(lines.last().unwrap().width(), 0);
		}
	}
}
