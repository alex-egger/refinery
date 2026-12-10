//! Startup splash (`BootState`) and the welcome card that outlives it.
//!
//! The splash is the wordmark. For its first second the cells hold flickering static that a
//! band of the accent sweeps into the letters, left to right. It stays up until the agent is
//! ready and for at least [`MIN_SPLASH`], so the wordmark always finishes forming.

mod banner;

pub(crate) use banner::{BannerFacts, build_welcome_banner_lines};
use banner::{label, status_item_spans};

use std::time::{Duration, Instant};

use ratatui::{
	buffer::Cell,
	style::{Color, Modifier, Style},
	text::{Line, Span},
};

use super::{
	mascot::{COLS, Mascot, Mood},
	state::{format_duration, spinner_at},
	theme::{
		ACCENT_OK, ACCENT_WARN, FLAME, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED,
		smooth_progress_bar,
	},
};
use crate::mcp::{McpBootEvent, McpServerSpec};
use crate::tui::cards::{dim, muted};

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

/// Rows the splash needs before the factory stands over the wordmark.
const PLANT_MIN_HEIGHT: u16 = 21;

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

/// A model being fetched before the agent can start: `done` of the `total` bytes of `file`.
#[derive(Debug, Clone)]
struct ModelSlot {
	model: String,
	file: String,
	done: u64,
	total: u64,
}

/// Live UI state for the splash shown while the agent initializes.
pub(crate) struct BootState {
	model: String,
	/// The provider and where its key came from: `openai · OPENAI_API_KEY`.
	provider: String,
	workspace: String,
	mcp_slots: Vec<McpSlot>,
	/// Models being fetched before the agent can start, shown after the MCP rows.
	model_slots: Vec<ModelSlot>,
	display_progress: f32,
	agent_ready: bool,
	ready_hold_ticks: usize,
	started: Instant,
	/// When the agent became ready; the "ready" band starts from here.
	ready_after: Option<Instant>,
	/// The factory over the wordmark: it works while the agent loads and ships when it is ready.
	mascot: Mascot,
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
			model_slots: Vec::new(),
			display_progress: 0.14,
			agent_ready: false,
			ready_hold_ticks: 0,
			started: Instant::now(),
			ready_after: None,
			mascot: Mascot::new(),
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

	/// A model is being fetched before the agent can start: `done` of the `total` bytes of `file`.
	pub fn fetching(&mut self, model: &str, file: &str, done: u64, total: u64) {
		match self.model_slots.iter_mut().find(|slot| slot.model == model) {
			Some(slot) => {
				slot.file = file.to_string();
				slot.done = done;
				slot.total = total;
			}
			None => self.model_slots.push(ModelSlot {
				model: model.to_string(),
				file: file.to_string(),
				done,
				total,
			}),
		}
	}

	/// The model is here: its line leaves the splash.
	pub fn fetched(&mut self, model: &str) {
		self.model_slots.retain(|slot| slot.model != model);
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

	/// Advance smooth progress interpolation by one frame of the animation clock.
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

		// The share of the gap one frame closes. The bar was tuned at thirty frames a second, and
		// two frames at sixty make one of those, so a frame closes the square root of what one
		// did then and the bar moves at the speed it was drawn at.
		let speed: f32 = if self.agent_ready { 0.34 } else { 0.18 };
		self.display_progress +=
			(target - self.display_progress) * (1.0 - (1.0 - speed).sqrt());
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
		self.agent_ready && self.ready_hold_ticks >= 8 && self.started.elapsed() >= MIN_SPLASH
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
			self.render_splash_lines(area_width, area_height, tick, elapsed, finished)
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
		area_height: u16,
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

		let mut lines: Vec<Line<'static>> = Vec::new();
		let plant_rows = if area_height >= PLANT_MIN_HEIGHT {
			let rows = self.plant_lines(usize::from(area_width), tick);
			let count = rows.len();
			lines.extend(rows);
			count
		} else {
			0
		};
		lines.extend(
			WORDMARK
				.iter()
				.enumerate()
				.map(|(row, glyphs)| wordmark_line(row, glyphs, t, ready_at, tick)),
		);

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

			let spinner = spinner_at(tick);
			for slot in &self.mcp_slots {
				let name = format!("mcp :: {}", slot.name);
				let (icon, color, detail, timing) = match &slot.state {
					McpSlotState::Connecting => (
						spinner,
						FLAME,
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

			// One row per model being fetched, after the MCP servers. The splash's own progress
			// bar is not moved by a download; the row tells that story on its own.
			let max_w = usize::from(area_width).min(usize::from(WORDMARK_WIDTH));
			for slot in &self.model_slots {
				let name = format!("{} :: {}", slot.model, slot.file);
				let detail =
					format!("{} of {}", human_size(slot.done), human_size(slot.total));
				let percent = Some(format!("{}%", fetch_percent(slot.done, slot.total)));
				let spans = clipped_to_width(
					status_item_spans(spinner, FLAME, &name, &detail, percent),
					max_w,
				);
				lines.push(Line::from(spans));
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
		progress.push(dim(" · "));
		progress.push(Span::styled(
			state_label,
			Style::default()
				.fg(if state_label == "ready" {
					ACCENT_OK
				} else {
					FLAME
				})
				.add_modifier(Modifier::BOLD),
		));
		progress.push(dim(format!(" · {}", format_duration(elapsed))));
		lines.push(Line::from(progress));

		// The works carry their own margin, so they are centred on the window and not on the
		// wordmark; everything else is centred on the wordmark.
		for line in lines.iter_mut().skip(plant_rows) {
			line.spans.insert(0, Span::raw(margin.clone()));
		}
		lines
	}

	/// The works over the wordmark, working while the agent loads and shipping what they made
	/// once the agent is ready. They are wider than the wordmark, so they take the window's own
	/// width, centred, and clip at the edges of a window too narrow to hold them.
	fn plant_lines(&self, width: usize, tick: usize) -> Vec<Line<'static>> {
		let mood = if self.agent_ready {
			Mood::Pleased
		} else {
			Mood::Working
		};
		let sprite = self.mascot.frame(mood, tick);
		let shown = width.min(usize::from(COLS));
		let lead = width.saturating_sub(usize::from(COLS)) / 2;
		let tail = width.saturating_sub(lead + shown);
		let last = sprite.len().saturating_sub(1);
		sprite
			.iter()
			.enumerate()
			.map(|(row, cells)| {
				let mut spans = Vec::new();
				if lead > 0 {
					spans.push(Span::raw(" ".repeat(lead)));
				}
				spans.extend(line_of_cells(&cells[..shown]).spans);
				if row == last && tail > 0 {
					spans.extend(line_of_cells(&Mascot::rule(tail)).spans);
				}
				Line::from(spans)
			})
			.collect()
	}

	/// A few plain rows for a viewport too small to hold the wordmark.
	fn render_compact_lines(
		&self,
		area_width: u16,
		tick: usize,
		elapsed: Duration,
		finished: bool,
	) -> Vec<Line<'static>> {
		let icon = if finished { "✓" } else { spinner_at(tick) };
		let pct = (self.display_progress * 100.0).round() as u8;

		let mut lines = vec![Line::from(vec![
			Span::raw(" "),
			Span::styled(
				format!("{icon} "),
				Style::default()
					.fg(if finished { ACCENT_OK } else { FLAME })
					.add_modifier(Modifier::BOLD),
			),
			Span::styled(
				"refinery",
				Style::default()
					.fg(TEXT_BRIGHT)
					.add_modifier(Modifier::BOLD),
			),
			muted(format!(" · {pct}% · {}", format_duration(elapsed))),
		])];

		// A download is one more segment of the status line here; there is no room for a row of
		// its own.
		for slot in &self.model_slots {
			let segment = format!(
				" · fetching {} · {}%",
				slot.model,
				fetch_percent(slot.done, slot.total)
			);
			if let Some(line) = lines.first_mut() {
				line.spans.push(muted(segment));
			}
		}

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

/// One row of cells as a line, so a sprite can stand in a block of text.
fn line_of_cells(cells: &[Cell]) -> Line<'static> {
	Line::from(
		cells
			.iter()
			.map(|cell| {
				let mut style = Style::default().fg(cell.fg);
				if cell.bg != Color::Reset {
					style = style.bg(cell.bg);
				}
				Span::styled(cell.symbol().to_string(), style)
			})
			.collect::<Vec<_>>(),
	)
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
	let accent = Style::default().fg(FLAME);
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

/// A size as a person reads it, the way a model's size is read everywhere: megabytes under a
/// gigabyte, one decimal from one up.
pub(super) fn human_size(bytes: u64) -> String {
	crate::models::size(bytes)
}

/// How far a fetch has got, as a whole percent of the whole.
fn fetch_percent(done: u64, total: u64) -> u64 {
	if total == 0 {
		return 0;
	}
	done.min(total).saturating_mul(100) / total
}

/// Trim `spans` to at most `max_w` display columns; a trimmed row ends on an ellipsis.
pub(super) fn clipped_to_width(spans: Vec<Span<'static>>, max_w: usize) -> Vec<Span<'static>> {
	if max_w == 0 {
		return Vec::new();
	}
	let total_w: usize = spans.iter().map(Span::width).sum();
	if total_w <= max_w {
		return spans;
	}

	let mut out: Vec<Span<'static>> = Vec::with_capacity(spans.len() + 1);
	let budget = max_w - 1; // one column stays for the ellipsis
	let mut used = 0usize;
	for span in spans {
		if used >= budget {
			break;
		}
		if used + span.width() <= budget {
			used += span.width();
			out.push(span);
			continue;
		}
		let mut acc = String::new();
		let mut acc_w = 0usize;
		for ch in span.content.chars() {
			let cw = Span::raw(ch.to_string()).width();
			if used + acc_w + cw > budget {
				break;
			}
			acc.push(ch);
			acc_w += cw;
		}
		if !acc.is_empty() {
			out.push(Span::styled(acc, span.style));
		}
		break;
	}
	out.push(dim("…"));
	out
}

/// Flickering static, re-rolled every fourth frame. One cell in five stays blank so it breathes.
fn static_at(row: usize, col: usize, tick: usize) -> &'static str {
	let seed = ((row * 131 + col) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
		^ ((tick / 4) as u64).wrapping_mul(0xD1B5_4A32_D192_ED03);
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
mod tests;
