//! Animated startup screen (`BootState`) and permanent scrollback welcome card.
//!
//! Submodules:
//! - [`banner`]: Permanent scrollback welcome banner and shared box-drawing frame helpers.

mod banner;

pub(crate) use banner::build_welcome_banner_lines;
use banner::{
	build_bottom_border, build_divider, build_top_border, frame_row, status_item_spans,
};

use std::time::Duration;

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use super::{
	state::{SPINNER_FRAMES, format_duration},
	theme::{
		ACCENT_OK, ACCENT_OK_RGB, ACCENT_WARN, BORDER_DIM, BRAND_CYAN, BRAND_CYAN_RGB,
		BRAND_INDIGO, BRAND_TEAL, BRAND_VIOLET, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED,
		lerp_rgb, loop_wave_color, shimmer_spans, smooth_progress_bar,
	},
};
use crate::loop_v1::mcp::{McpBootEvent, McpServerSpec};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Ordered `(row, col)` perimeter coordinates tracing a continuous figure-8 (`∞`)
/// across the 3×11 coupled-loop glyph.
const FIGURE_EIGHT_PATH: &[(usize, usize)] = &[
	(1, 4),
	(0, 4),
	(0, 3),
	(0, 2),
	(0, 1),
	(0, 0),
	(1, 0),
	(2, 0),
	(2, 1),
	(2, 2),
	(2, 3),
	(2, 4),
	(1, 5),
	(1, 6),
	(2, 6),
	(2, 7),
	(2, 8),
	(2, 9),
	(2, 10),
	(1, 10),
	(0, 10),
	(0, 9),
	(0, 8),
	(0, 7),
	(0, 6),
	(1, 5),
];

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

/// Live UI state for the animated initialization viewport.
pub(crate) struct BootState {
	model: String,
	workspace: String,
	native_tools: usize,
	mcp_slots: Vec<McpSlot>,
	display_progress: f32,
	agent_ready: bool,
	ready_hold_ticks: usize,
}

impl BootState {
	pub fn new(
		model: String,
		workspace: String,
		native_tools: usize,
		specs: &[McpServerSpec],
	) -> Self {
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
			native_tools,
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

	/// Build visual lines fitting inside `(area_width, area_height)` for the current `tick`.
	pub fn render_lines(
		&self,
		area_width: u16,
		area_height: u16,
		tick: usize,
		elapsed: Duration,
	) -> Vec<Line<'static>> {
		let finished = self.display_progress >= 0.999;

		if area_height < 11 || area_width < 52 {
			return self.render_compact_lines(
				area_width,
				area_height,
				tick,
				elapsed,
				finished,
			);
		}

		let box_w = (area_width as usize).min(82);
		let inner_w = box_w.saturating_sub(4);
		let border_color = if finished { ACCENT_OK } else { BORDER_DIM };

		let mut out = Vec::with_capacity(area_height as usize);
		out.push(build_top_border(
			box_w,
			"∞ RECURSIVE CODEGEN HARNESS",
			&format!("v{VERSION}"),
			border_color,
			tick,
		));

		let emblem = render_loop_emblem(tick, finished);

		let mut hero0 = vec![Span::raw(" ")];
		hero0.extend(emblem[0].clone());
		hero0.push(Span::raw("   "));
		hero0.extend(shimmer_spans(
			"LOOP // ENGINEERING",
			tick,
			0.04,
			0.045,
			true,
		));
		out.push(frame_row(hero0, inner_w, border_color));

		let mut hero1 = vec![Span::raw(" ")];
		hero1.extend(emblem[1].clone());
		hero1.push(Span::styled(
			"   self-improving rust agent · ",
			Style::default().fg(TEXT_MUTED),
		));
		hero1.push(Span::styled(
			"LINE#HASH",
			Style::default().fg(BRAND_TEAL).add_modifier(Modifier::BOLD),
		));
		hero1.push(Span::styled(" toolkit", Style::default().fg(TEXT_MUTED)));
		out.push(frame_row(hero1, inner_w, border_color));

		let mut hero2 = vec![Span::raw(" ")];
		hero2.extend(emblem[2].clone());
		hero2.push(Span::styled("   workspace ", Style::default().fg(TEXT_DIM)));
		hero2.push(Span::styled(
			self.workspace.clone(),
			Style::default().fg(TEXT_BODY),
		));
		hero2.push(Span::styled(" · model ", Style::default().fg(TEXT_DIM)));
		hero2.push(Span::styled(
			self.model.clone(),
			Style::default().fg(BRAND_INDIGO),
		));
		out.push(frame_row(hero2, inner_w, border_color));

		out.push(build_divider(box_w, border_color));

		let max_status_rows = (area_height as usize).saturating_sub(8).max(1);
		let mut checklist = Vec::with_capacity(2 + self.mcp_slots.len());

		checklist.push(status_item_spans(
			"✓",
			ACCENT_OK,
			"credentials",
			".env.toml verified",
			None,
		));
		checklist.push(status_item_spans(
			"✓",
			ACCENT_OK,
			"native tools",
			&format!("{} workspace & cargo tools mounted", self.native_tools),
			None,
		));

		let spinner = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
		for (idx, slot) in self.mcp_slots.iter().enumerate() {
			let label = format!("mcp :: {}", slot.name);
			let row_spans = match &slot.state {
				McpSlotState::Connecting => {
					let pulse = loop_wave_color((idx as f32) * 0.22 - (tick as f32) * 0.06);
					status_item_spans(
						spinner,
						pulse,
						&label,
						"spawning stdio server & discovering tools…",
						Some(format_duration(elapsed)),
					)
				}
				McpSlotState::Ready {
					tool_count,
					elapsed: d,
				} => status_item_spans(
					"✓",
					ACCENT_OK,
					&label,
					&format!("{tool_count} tools registered"),
					Some(format_duration(*d)),
				),
				McpSlotState::Failed { elapsed: d } => status_item_spans(
					"⚠",
					ACCENT_WARN,
					&label,
					"unavailable (continuing without server)",
					Some(format_duration(*d)),
				),
			};
			checklist.push(row_spans);
		}

		for row_spans in checklist.into_iter().take(max_status_rows) {
			out.push(frame_row(row_spans, inner_w, border_color));
		}

		out.push(build_divider(box_w, border_color));

		let pct = (self.display_progress * 100.0).round() as u8;
		let state_label = if finished { "online" } else { "initializing" };
		let state_color = if finished { ACCENT_OK } else { BRAND_CYAN };
		let right_meta = format!(" {pct:>3}% · {state_label} · {}", format_duration(elapsed));
		let bar_w = inner_w
			.saturating_sub(right_meta.chars().count() + 1)
			.max(8);

		let mut prog_spans = vec![Span::raw(" ")];
		prog_spans.extend(smooth_progress_bar(bar_w, self.display_progress, tick));
		prog_spans.push(Span::styled(
			format!(" {pct:>3}%"),
			Style::default()
				.fg(TEXT_BRIGHT)
				.add_modifier(Modifier::BOLD),
		));
		prog_spans.push(Span::styled(" · ", Style::default().fg(TEXT_DIM)));
		prog_spans.push(Span::styled(
			state_label,
			Style::default()
				.fg(state_color)
				.add_modifier(Modifier::BOLD),
		));
		prog_spans.push(Span::styled(
			format!(" · {}", format_duration(elapsed)),
			Style::default().fg(TEXT_DIM),
		));
		out.push(frame_row(prog_spans, inner_w, border_color));

		out.push(build_bottom_border(box_w, border_color));
		out
	}

	fn render_compact_lines(
		&self,
		area_width: u16,
		area_height: u16,
		tick: usize,
		elapsed: Duration,
		finished: bool,
	) -> Vec<Line<'static>> {
		let spinner = if finished {
			"✓"
		} else {
			SPINNER_FRAMES[tick % SPINNER_FRAMES.len()]
		};
		let pct = (self.display_progress * 100.0).round() as u8;
		let mut lines = Vec::new();

		let mut hdr = vec![Span::styled(
			format!(" {spinner} "),
			Style::default()
				.fg(if finished { ACCENT_OK } else { BRAND_CYAN })
				.add_modifier(Modifier::BOLD),
		)];
		hdr.extend(shimmer_spans("loop-engineering", tick, 0.05, 0.06, true));
		hdr.push(Span::styled(
			format!(" · {pct}% · {}", format_duration(elapsed)),
			Style::default().fg(TEXT_MUTED),
		));
		lines.push(Line::from(hdr));

		if area_height >= 2 {
			let bar_w = (area_width as usize).saturating_sub(4).clamp(8, 48);
			let mut bar_line = vec![Span::raw("   ")];
			bar_line.extend(smooth_progress_bar(bar_w, self.display_progress, tick));
			lines.push(Line::from(bar_line));
		}

		lines
	}
}

fn render_loop_emblem(tick: usize, finished: bool) -> [Vec<Span<'static>>; 3] {
	const TEMPLATE: [[char; 11]; 3] = [
		['╭', '─', '─', '─', '╮', ' ', '╭', '─', '─', '─', '╮'],
		['│', ' ', '◈', ' ', '├', '─', '┤', ' ', '◈', ' ', '│'],
		['╰', '─', '─', '─', '╯', ' ', '╰', '─', '─', '─', '╯'],
	];

	let path_len = FIGURE_EIGHT_PATH.len();
	let head_idx = tick % path_len;

	let mut rows: [Vec<Span<'static>>; 3] = [Vec::new(), Vec::new(), Vec::new()];

	for (r, row_chars) in TEMPLATE.iter().enumerate() {
		let mut spans = Vec::with_capacity(11);
		for (c, &ch) in row_chars.iter().enumerate() {
			if ch == ' ' {
				spans.push(Span::raw(" "));
				continue;
			}

			if ch == '◈' {
				let style = if finished {
					Style::default().fg(ACCENT_OK).add_modifier(Modifier::BOLD)
				} else {
					let left_active = head_idx < path_len / 2;
					let active = (c == 2 && left_active) || (c == 8 && !left_active);
					if active {
						Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD)
					} else {
						Style::default().fg(BRAND_VIOLET)
					}
				};
				spans.push(Span::styled("◈", style));
				continue;
			}

			if finished {
				let t = (c as f32) / 10.0;
				let col = lerp_rgb(BRAND_CYAN_RGB, ACCENT_OK_RGB, t);
				spans.push(Span::styled(ch.to_string(), Style::default().fg(col)));
				continue;
			}

			let trail_dist = FIGURE_EIGHT_PATH
				.iter()
				.enumerate()
				.filter(|(_, pos)| **pos == (r, c))
				.map(|(idx, _)| (head_idx + path_len - idx) % path_len)
				.min()
				.unwrap_or(path_len);

			let style = match trail_dist {
				0 => Style::default()
					.fg(TEXT_BRIGHT)
					.add_modifier(Modifier::BOLD),
				1 | 2 => Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
				3 | 4 => Style::default().fg(BRAND_TEAL),
				5 | 6 => Style::default().fg(BRAND_INDIGO),
				7 | 8 => Style::default().fg(BRAND_VIOLET),
				_ => Style::default().fg(BORDER_DIM),
			};
			spans.push(Span::styled(ch.to_string(), style));
		}
		rows[r] = spans;
	}

	rows
}

#[cfg(test)]
mod tests {
	use super::*;

	const SAMPLE_SPECS: &[McpServerSpec] = &[
		McpServerSpec::new_static("ddgs", "ddgs mcp"),
		McpServerSpec::new_static("time", "uvx mcp-server-time"),
	];

	#[test]
	fn boot_card_rows_maintain_exact_box_alignment_and_reach_completion() {
		let mut boot = BootState::new(
			"moonshotai/kimi-k3.1-pro".to_string(),
			"loop-engineering".to_string(),
			12,
			SAMPLE_SPECS,
		);
		boot.apply_event(McpBootEvent::Ready {
			name: "ddgs".to_string(),
			tool_count: 5,
			elapsed: Duration::from_millis(120),
		});

		let lines = boot.render_lines(90, 16, 5, Duration::from_millis(200));
		assert!(!lines.is_empty());
		for line in &lines {
			assert_eq!(line.width(), 82);
		}

		boot.mark_agent_ready();
		for _ in 0..30 {
			boot.step();
		}
		assert!(boot.is_complete());
	}

	#[test]
	fn welcome_banner_maintains_exact_box_alignment_across_widths() {
		for width in [60u16, 80, 120] {
			let lines = build_welcome_banner_lines(
				width,
				"loop-engineering",
				"moonshotai/kimi-k3.1-pro",
				12,
				17,
				&[("ddgs".to_string(), 5)],
				&[],
				Duration::from_millis(340),
			);
			let expected_w = (width as usize).clamp(40, 86);
			for line in &lines[..lines.len() - 1] {
				assert_eq!(line.width(), expected_w);
			}
		}
	}
}
