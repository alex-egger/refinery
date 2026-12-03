//! Startup splash (`BootState`) and the welcome card that outlives it.
//!
//! The splash is the wordmark. For its first second the cells hold flickering static that a
//! band of the accent sweeps into the letters, left to right. It stays up until the agent is
//! ready and for at least [`MIN_SPLASH`], so the wordmark always finishes forming.

mod banner;

pub(crate) use banner::build_welcome_banner_lines;
use banner::{label, status_item_spans};

use std::time::{Duration, Instant};

use ratatui::{
	style::{Modifier, Style},
	text::{Line, Span},
};

use super::{
	state::{SPINNER_FRAMES, format_duration},
	theme::{
		ACCENT_OK, ACCENT_WARN, BRAND_CYAN, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED,
		smooth_progress_bar,
	},
};
use crate::loop_v1::mcp::{McpBootEvent, McpServerSpec};

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The wordmark, one line per row of glyphs. Standard box-drawing characters only.
const WORDMARK: [&str; 6] = [
	"██████╗  ███████╗ ███████╗ ██╗ ███╗   ██╗ ███████╗ ██████╗  ██╗   ██╗",
	"██╔══██╗ ██╔════╝ ██╔════╝ ██║ ████╗  ██║ ██╔════╝ ██╔══██╗ ╚██╗ ██╔╝",
	"██████╔╝ █████╗   █████╗   ██║ ██╔██╗ ██║ █████╗   ██████╔╝  ╚████╔╝ ",
	"██╔══██╗ ██╔══╝   ██╔══╝   ██║ ██║╚██╗██║ ██╔══╝   ██╔══██╗   ╚██╔╝  ",
	"██║  ██║ ███████╗ ██║      ██║ ██║ ╚████║ ███████╗ ██║  ██║    ██║   ",
	"╚═╝  ╚═╝ ╚══════╝ ╚═╝      ╚═╝ ╚═╝  ╚═══╝ ╚══════╝ ╚═╝  ╚═╝    ╚═╝   ",
];

/// Columns in one line of the wordmark; the tests keep this honest.
const WORDMARK_WIDTH: u16 = 69;

/// The splash stays up at least this long, however quick the boot is.
const MIN_SPLASH: Duration = Duration::from_millis(2200);

/// How long the band takes to cross the wordmark.
const SWEEP: f32 = 1.2;

/// How long the band that marks "ready" takes to cross it.
const READY_SWEEP: f32 = 0.45;

/// Half the width of a band, in columns.
const BAND_HALF: f32 = 3.0;

/// Static is drawn from these, in every font's box-drawing and shade range.
const STATIC: [&str; 8] = ["█", "▓", "▒", "░", "║", "═", "╗", "╚"];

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

/// Live UI state for the splash shown while the agent initializes.
pub(crate) struct BootState {
	model: String,
	/// The provider and where its key came from: `openai · OPENAI_API_KEY`.
	provider: String,
	workspace: String,
	mcp_slots: Vec<McpSlot>,
	display_progress: f32,
	agent_ready: bool,
	ready_hold_ticks: usize,
	started: Instant,
	/// When the agent became ready; the "ready" band starts from here.
	ready_after: Option<Instant>,
}

impl BootState {
	pub fn new(
		model: String,
		provider: String,
		workspace: String,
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
			provider,
			workspace,
			mcp_slots,
			display_progress: 0.14,
			agent_ready: false,
			ready_hold_ticks: 0,
			started: Instant::now(),
			ready_after: None,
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
		if self.ready_after.is_none() {
			self.ready_after = Some(Instant::now());
		}
	}

	/// How long after launch the agent was ready, once it was.
	pub fn ready_in(&self) -> Option<Duration> {
		self.ready_after.map(|at| at.duration_since(self.started))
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

	/// Returns `true` once the agent is initialized, the completion sweep has landed, and the
	/// splash has had [`MIN_SPLASH`] on screen.
	pub fn is_complete(&self) -> bool {
		self.agent_ready && self.ready_hold_ticks >= 4 && self.started.elapsed() >= MIN_SPLASH
	}

	/// Lines for the splash at this `tick`, centred vertically in a viewport `area_height` rows tall.
	pub fn render_lines(
		&self,
		area_width: u16,
		area_height: u16,
		tick: usize,
		elapsed: Duration,
	) -> Vec<Line<'static>> {
		let finished = self.display_progress >= 0.999;

		let lines = if area_height < 12 || area_width < WORDMARK_WIDTH + 4 {
			self.render_compact_lines(area_width, tick, elapsed, finished)
		} else {
			self.render_splash_lines(area_width, tick, elapsed, finished)
		};

		let pad = (usize::from(area_height).saturating_sub(lines.len())) / 2;
		std::iter::repeat_n(Line::default(), pad)
			.chain(lines)
			.collect()
	}

	/// The wordmark, then what is loading, then the progress bar. Rows without a frame.
	fn render_splash_lines(
		&self,
		area_width: u16,
		tick: usize,
		elapsed: Duration,
		finished: bool,
	) -> Vec<Line<'static>> {
		let t = elapsed.as_secs_f32();
		let ready_at = self
			.ready_after
			.map(|at| at.duration_since(self.started).as_secs_f32());

		// The whole block is centred on the wordmark.
		let margin = " ".repeat(usize::from(area_width.saturating_sub(WORDMARK_WIDTH)) / 2);

		let mut lines: Vec<Line<'static>> = WORDMARK
			.iter()
			.enumerate()
			.map(|(row, glyphs)| wordmark_line(row, glyphs, t, ready_at, tick))
			.collect();

		lines.push(Line::default());

		// The facts only come forward once the wordmark is nearly formed.
		if t >= SWEEP * 0.8 {
			let model = label("model");
			let body = Style::default().fg(TEXT_BODY);
			let muted = Style::default().fg(TEXT_MUTED);
			lines.push(Line::from(vec![
				model,
				Span::styled(self.model.clone(), body),
			]));
			let provider = label("provider");
			lines.push(Line::from(vec![
				provider,
				Span::styled(self.provider.clone(), muted),
			]));
			let workspace = label("workspace");
			lines.push(Line::from(vec![
				workspace,
				Span::styled(self.workspace.clone(), body),
			]));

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
				lines.push(Line::from(status_item_spans(
					icon, color, &name, &detail, timing,
				)));
			}
		}

		lines.push(Line::default());

		let pct = (self.display_progress * 100.0).round() as u8;
		// The agent can be ready before the wordmark exists; it does not get to say so first.
		let state_label = if t < SWEEP * 0.8 {
			"starting"
		} else if finished {
			"ready"
		} else {
			"initializing"
		};
		let right_meta = format!(" {pct:>3}% · {state_label} · {}", format_duration(elapsed));
		let bar_w = usize::from(area_width)
			.saturating_sub(2 * margin.len() + 4 + right_meta.chars().count())
			.clamp(8, 34);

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
				.fg(if state_label == "ready" {
					ACCENT_OK
				} else {
					BRAND_CYAN
				})
				.add_modifier(Modifier::BOLD),
		));
		progress.push(Span::styled(
			format!(" · {}", format_duration(elapsed)),
			Style::default().fg(TEXT_DIM),
		));
		lines.push(Line::from(progress));

		for line in &mut lines {
			line.spans.insert(0, Span::raw(margin.clone()));
		}
		lines
	}

	/// A few plain rows for a viewport too small to hold the wordmark.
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

/// One row of the wordmark at time `t`, as runs of equally styled glyphs.
fn wordmark_line(
	row: usize,
	glyphs: &str,
	t: f32,
	ready_at: Option<f32>,
	tick: usize,
) -> Line<'static> {
	let mut spans: Vec<Span<'static>> = Vec::new();
	let mut run = String::new();
	let mut run_style = Style::default();

	for (col, glyph) in glyphs.chars().enumerate() {
		let (glyph, style) = splash_cell(glyph, row, col, t, ready_at, tick);
		if !run.is_empty() && style != run_style {
			spans.push(Span::styled(std::mem::take(&mut run), run_style));
		}
		run_style = style;
		run.push_str(&glyph);
	}
	spans.push(Span::styled(run, run_style));
	Line::from(spans)
}

/// What one wordmark cell shows at time `t`: static until the band reaches its column, the
/// letter glyph in the accent while the band is on it, and the letter in bright text behind it.
/// Every column yields exactly one cell, blank ones included, so the grid never shifts.
fn splash_cell(
	glyph: char,
	row: usize,
	col: usize,
	t: f32,
	ready_at: Option<f32>,
	tick: usize,
) -> (String, Style) {
	let bright = Style::default().fg(TEXT_BRIGHT);
	let accent = Style::default().fg(BRAND_CYAN);
	let x = col as f32;
	let cols = WORDMARK_WIDTH as f32;
	if glyph == ' ' && t >= SWEEP {
		return (" ".to_string(), Style::default());
	}

	if t < SWEEP {
		let front = (t / SWEEP) * (cols + 2.0 * BAND_HALF) - BAND_HALF;
		let behind = front - x;
		if behind < -BAND_HALF {
			return (
				static_at(row, col, tick).to_string(),
				Style::default().fg(TEXT_DIM),
			);
		}
		if glyph == ' ' {
			return (" ".to_string(), Style::default());
		}
		if behind < BAND_HALF {
			return (glyph.to_string(), accent);
		}
		return (glyph.to_string(), bright);
	}

	// Settled. A band of the accent crosses once when the agent is ready, and a duller one
	// keeps crossing after that so the screen never freezes on a slow boot.
	let settled_from = ready_at.map_or(SWEEP, |at| at.max(SWEEP));
	let since = t - settled_from;
	if (0.0..READY_SWEEP).contains(&since) {
		let centre = (since / READY_SWEEP) * (cols + 2.0 * BAND_HALF) - BAND_HALF;
		if (centre - x).abs() < BAND_HALF {
			return (glyph.to_string(), accent);
		}
	} else {
		const PERIOD: f32 = 2.6;
		let phase = (since.max(0.0) - READY_SWEEP).rem_euclid(PERIOD) / PERIOD;
		let centre = phase * (cols + 8.0) - 4.0;
		if (centre - x).abs() < 1.5 {
			return (glyph.to_string(), Style::default().fg(TEXT_MUTED));
		}
	}
	(glyph.to_string(), bright)
}

/// Flickering static, re-rolled every other frame. One cell in five stays blank so it breathes.
fn static_at(row: usize, col: usize, tick: usize) -> &'static str {
	let seed = ((row * 131 + col) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
		^ ((tick / 2) as u64).wrapping_mul(0xD1B5_4A32_D192_ED03);
	let mut z = seed ^ (seed >> 30);
	z = z.wrapping_mul(0xBF58_476D_1CE4_E5B9);
	z ^= z >> 27;
	z = z.wrapping_mul(0x94D0_49BB_1331_11EB);
	let h = z ^ (z >> 31);
	if h.is_multiple_of(5) {
		" "
	} else {
		STATIC[(h >> 32) as usize % STATIC.len()]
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
	fn wordmark_cells_go_from_static_through_the_accent_to_bright() {
		let fg = |t: f32, col: usize| splash_cell('█', 0, col, t, None, 3).1.fg;
		assert_eq!(fg(0.1, 60), Some(TEXT_DIM));
		assert_eq!(fg(0.1, 2), Some(BRAND_CYAN));
		assert_eq!(fg(0.1, 0), Some(TEXT_BRIGHT));
		assert_eq!(fg(1.6, 60), Some(TEXT_BRIGHT));
		assert_eq!(splash_cell(' ', 0, 60, 1.6, None, 3).1.fg, None);
	}

	#[test]
	fn splash_shows_the_wordmark_and_holds_until_the_minimum_is_up() {
		let mut boot = BootState::new(
			"moonshotai/kimi-k3.1-pro".to_string(),
			"openai-compatible · ~/.env.toml".to_string(),
			"refinery".to_string(),
			SAMPLE_SPECS,
		);
		boot.apply_event(McpBootEvent::Ready {
			name: "ddgs".to_string(),
			tool_count: 5,
			elapsed: Duration::from_millis(120),
		});

		let lines = boot.render_lines(100, 18, 3, Duration::from_millis(1600));
		let drawn: Vec<String> = lines
			.iter()
			.filter(|l| l.width() > 0)
			.map(Line::to_string)
			.collect();
		assert!(drawn[0].contains("██████╗  ███████╗ ███████╗ ██╗ ███╗   ██╗"));
		assert!(drawn.iter().any(|l| l.contains("5 tools registered")));
		assert!(
			drawn
				.iter()
				.any(|l| l.contains("ready") || l.contains("initializing")),
			"{drawn:?}"
		);
		assert_eq!(
			WORDMARK
				.iter()
				.map(|l| l.chars().count())
				.collect::<Vec<_>>(),
			vec![usize::from(WORDMARK_WIDTH); 6]
		);

		boot.mark_agent_ready();
		for _ in 0..30 {
			boot.step();
		}
		assert!(
			!boot.is_complete(),
			"the splash has a minimum time on screen"
		);
	}

	#[test]
	fn welcome_card_keeps_exact_box_alignment_across_widths() {
		for width in [60u16, 80, 120] {
			let lines = build_welcome_banner_lines(
				width,
				"refinery",
				"moonshotai/kimi-k3.1-pro",
				"openai-compatible · ~/.env.toml",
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
