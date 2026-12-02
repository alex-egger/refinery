//! Structured top header bar, framed composer chrome, and Vim statusline footer.

use ratatui::{
	style::{Color, Modifier, Style},
	text::{Line, Span},
};

use super::{
	composer::{Composer, VimMode},
	render::sanitize_text,
	state::{SPINNER_FRAMES, StatusSnapshot, TurnUiState, format_duration},
	theme::{
		ACCENT_OK, ACCENT_WARN, BADGE_FG_DARK, BORDER_DIM, BRAND_CYAN, BRAND_INDIGO,
		BRAND_VIOLET, DRAWER_BORDER, ORCHESTRATOR_BADGE, SUBAGENT_BADGE, SURFACE_BAR_BG,
		SURFACE_PILL_BG, TEXT_BODY, TEXT_BRIGHT, TEXT_DIM, TEXT_MUTED, format_tokens,
		loop_wave_color, shimmer_spans,
	},
};

/// Build the full-width top HUD header bar displaying workspace, model, tools, and session spend.
pub(crate) fn build_header_bar(
	status: &StatusSnapshot<'_>,
	width: u16,
	tick: usize,
) -> Line<'static> {
	let bg = SURFACE_BAR_BG;
	let sep = Span::styled(" │ ", Style::default().fg(BORDER_DIM).bg(bg));

	let indicator_span = if status.turn.is_some() {
		let spinner = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
		let col = loop_wave_color((tick as f32) * 0.06);
		Span::styled(
			format!(" {spinner} "),
			Style::default().fg(col).bg(bg).add_modifier(Modifier::BOLD),
		)
	} else {
		Span::styled(" ● ", Style::default().fg(ACCENT_OK).bg(bg))
	};

	let is_orchestrator = status.model.contains("kimi")
		|| status.model.contains("glm")
		|| status.model.contains("pro")
		|| status.model.contains("opus")
		|| status.model.contains("4");

	let role_badge = if is_orchestrator {
		Span::styled(
			" 👑 ORCHESTRATOR ",
			Style::default()
				.fg(BADGE_FG_DARK)
				.bg(ORCHESTRATOR_BADGE)
				.add_modifier(Modifier::BOLD),
		)
	} else {
		Span::styled(
			" ✦ AGENT ",
			Style::default()
				.fg(BADGE_FG_DARK)
				.bg(BRAND_CYAN)
				.add_modifier(Modifier::BOLD),
		)
	};

	let mut left = vec![
		role_badge,
		Span::styled(
			format!(" ⌂ {}", status.workspace),
			Style::default()
				.fg(TEXT_BRIGHT)
				.bg(bg)
				.add_modifier(Modifier::BOLD),
		),
		sep.clone(),
		indicator_span,
		Span::styled(
			status.model.to_string(),
			Style::default().fg(BRAND_CYAN).bg(bg),
		),
	];

	if status.active_subagents > 0 || status.queued_subagents > 0 {
		left.push(sep.clone());
		let sub_label = if status.queued_subagents > 0 {
			format!(
				" ⚡ {} active ({} queued) ",
				status.active_subagents, status.queued_subagents
			)
		} else {
			format!(" ⚡ {} subagent(s) ", status.active_subagents)
		};
		left.push(Span::styled(
			sub_label,
			Style::default()
				.fg(BADGE_FG_DARK)
				.bg(SUBAGENT_BADGE)
				.add_modifier(Modifier::BOLD),
		));
	}

	left.push(sep.clone());
	left.push(Span::styled(
		format!("{} tools", status.tool_count),
		Style::default().fg(TEXT_MUTED).bg(bg),
	));

	if status.unverified_files > 0 {
		left.push(sep);
		left.push(Span::styled(
			format!("⚠ {} unverified", status.unverified_files),
			Style::default()
				.fg(ACCENT_WARN)
				.bg(bg)
				.add_modifier(Modifier::BOLD),
		));
	}

	let cache_str = {
		let total = status.session_tokens + status.session_cached_tokens;
		if total > 0 && status.session_cached_tokens > 0 {
			let pct =
				((status.session_cached_tokens as f64 / total as f64) * 100.0).round() as u8;
			format!(" (⚡{pct}% cached)")
		} else {
			String::new()
		}
	};

	let live_turn_spend = status.live_turn_cost();
	let effective_cost = status.session_cost + live_turn_spend;
	let cap_suffix = status
		.max_session_cost_usd
		.map(|cap| format!("/${cap:.2}"))
		.unwrap_or_default();
	let spend_color = if status
		.max_session_cost_usd
		.is_some_and(|cap| cap > 0.0 && effective_cost / cap >= 0.8)
	{
		ACCENT_WARN
	} else {
		ACCENT_OK
	};
	let spend_span = if live_turn_spend > 0.000001 {
		Span::styled(
			format!(
				"{} tok{} · ~${:.5} (total ${:.5}{cap_suffix}) ",
				format_tokens(status.session_tokens),
				cache_str,
				live_turn_spend,
				effective_cost
			),
			Style::default()
				.fg(spend_color)
				.bg(bg)
				.add_modifier(Modifier::BOLD),
		)
	} else {
		Span::styled(
			format!(
				"{} tok{} · ${:.5}{cap_suffix} ",
				format_tokens(status.session_tokens),
				cache_str,
				status.session_cost
			),
			Style::default()
				.fg(spend_color)
				.bg(bg)
				.add_modifier(Modifier::BOLD),
		)
	};
	let right = vec![
		Span::styled(
			format!("{} msgs", status.message_count),
			Style::default().fg(TEXT_MUTED).bg(bg),
		),
		Span::styled(" │ ", Style::default().fg(BORDER_DIM).bg(bg)),
		spend_span,
	];

	compose_bar(left, Vec::new(), right, width as usize, bg)
}

/// Build the live turn activity bar shown between the live preview and composer during streaming.
pub(crate) fn build_activity_bar(
	turn: &TurnUiState,
	queued_prompts: usize,
	active_subagents: usize,
	queued_subagents: usize,
	_completed_subagents: usize,
	live_cost: f64,
	tick: usize,
) -> Line<'static> {
	let spinner = SPINNER_FRAMES[tick % SPINNER_FRAMES.len()];
	let elapsed = format_duration(turn.started_at.elapsed());
	let active_desc = if active_subagents > 0 || queued_subagents > 0 {
		let records = crate::loop_v1::tools::delegate::list_subagent_records();
		let running: Vec<_> = records.iter().filter(|r| r.status == "running").collect();
		if !running.is_empty() {
			let details: Vec<String> = running
				.iter()
				.take(2)
				.map(|r| {
					format!(
						"#{}({}·{})",
						r.id,
						r.role,
						r.model.rsplit('/').next().unwrap_or(&r.model)
					)
				})
				.collect();
			let suffix = if running.len() > 2 {
				format!(" (+{} more)", running.len() - 2)
			} else {
				String::new()
			};
			let q_suffix = if queued_subagents > 0 {
				format!(" · {queued_subagents} queued")
			} else {
				String::new()
			};
			format!(
				"⚡ fan-out {} subagents [{}{}]{}",
				running.len(),
				details.join(", "),
				suffix,
				q_suffix
			)
		} else if queued_subagents > 0 {
			format!("⚡ {queued_subagents} subagent(s) queued in pool")
		} else {
			format!("⚡ orchestrating {active_subagents} subagent(s)")
		}
	} else if let Some(last_tool) = turn.active_tools.last() {
		let tool_elapsed = format_duration(last_tool.started_at.elapsed());
		if turn.active_tools.len() > 1 {
			format!(
				"running {} (+{}) · {tool_elapsed}",
				last_tool.name,
				turn.active_tools.len() - 1
			)
		} else {
			format!("running {} · {tool_elapsed}", last_tool.name)
		}
	} else {
		turn.phase.clone()
	};
	let spin_color = loop_wave_color((tick as f32) * 0.06);
	let mut spans = vec![Span::styled(
		format!(" {spinner} "),
		Style::default().fg(spin_color).add_modifier(Modifier::BOLD),
	)];
	spans.extend(shimmer_spans(&active_desc, tick, 0.05, 0.04, true));
	if turn.step > 1 {
		spans.push(Span::styled(
			format!(" · step {}/{}", turn.step, turn.max_steps),
			Style::default().fg(TEXT_DIM),
		));
	}
	spans.push(Span::styled(
		format!(" · {elapsed}"),
		Style::default().fg(TEXT_BODY),
	));
	if live_cost > 0.000001 {
		spans.push(Span::styled(
			format!(" · ~${live_cost:.5}"),
			Style::default().fg(ACCENT_OK).add_modifier(Modifier::BOLD),
		));
	} else if turn.streamed_chars > 0 {
		spans.push(Span::styled(
			format!(" · {} chars", format_tokens(turn.streamed_chars as u64)),
			Style::default().fg(TEXT_DIM),
		));
	}
	if queued_prompts > 0 {
		spans.push(Span::styled(
			format!(" · 📥 queued: {queued_prompts}"),
			Style::default()
				.fg(BRAND_VIOLET)
				.add_modifier(Modifier::BOLD),
		));
	}
	Line::from(spans)
}

/// Build the structured queued prompts drawer when user has queued messages pending execution.
pub(crate) fn build_queued_prompts_drawer(
	queued: &[String],
	width: u16,
) -> Vec<Line<'static>> {
	if queued.is_empty() || width < 12 {
		return Vec::new();
	}

	let border_style = Style::default().fg(DRAWER_BORDER);
	let w = width as usize;
	let inner_w = w.saturating_sub(4);

	let title = format!(" 📥 queued messages ({}) ", queued.len());
	let title_span = Span::styled(
		title,
		Style::default()
			.fg(BRAND_VIOLET)
			.add_modifier(Modifier::BOLD),
	);
	let title_w = title_span.width();
	let fill_w = w.saturating_sub(title_w + 4);

	let top_border = Line::from(vec![
		Span::styled("╭─", border_style),
		title_span,
		Span::styled("─".repeat(fill_w), border_style),
		Span::styled("─╮", border_style),
	]);

	let mut lines = vec![top_border];

	for (idx, prompt) in queued.iter().take(3).enumerate() {
		let num = idx + 1;
		let clean = sanitize_text(prompt.trim());
		let single_line = clean.lines().next().unwrap_or("");
		let max_preview = inner_w.saturating_sub(10);
		let preview = if single_line.chars().count() > max_preview {
			let truncated: String = single_line
				.chars()
				.take(max_preview.saturating_sub(1))
				.collect();
			format!("{truncated}…")
		} else {
			single_line.to_string()
		};

		let prefix_span = Span::styled(
			format!(" {num}. "),
			Style::default().fg(BRAND_CYAN).add_modifier(Modifier::BOLD),
		);
		let quote_span =
			Span::styled(format!("\"{preview}\""), Style::default().fg(TEXT_BODY));
		let used = prefix_span.width() + quote_span.width();
		let pad = inner_w.saturating_sub(used);

		lines.push(Line::from(vec![
			Span::styled("│ ", border_style),
			prefix_span,
			quote_span,
			Span::raw(" ".repeat(pad)),
			Span::styled(" │", border_style),
		]));
	}

	if queued.len() > 3 {
		let extra = queued.len() - 3;
		let extra_msg = format!(" … (+{extra} more in queue — /steer to direct)");
		let extra_span = Span::styled(
			extra_msg,
			Style::default().fg(TEXT_DIM).add_modifier(Modifier::ITALIC),
		);
		let pad = inner_w.saturating_sub(extra_span.width());
		lines.push(Line::from(vec![
			Span::styled("│ ", border_style),
			extra_span,
			Span::raw(" ".repeat(pad)),
			Span::styled(" │", border_style),
		]));
	}

	let hint = " hints: /steer <msg> (steer) · /queue edit (pop) ";
	let hint_w = hint.chars().count();
	let bot_border = if w >= hint_w + 6 {
		let rem = w.saturating_sub(3 + hint_w);
		Line::from(vec![
			Span::styled("╰─", border_style),
			Span::styled(hint, Style::default().fg(TEXT_DIM)),
			Span::styled(format!("{}╯", "─".repeat(rem)), border_style),
		])
	} else {
		Line::from(Span::styled(
			format!("╰{}╯", "─".repeat(w.saturating_sub(2))),
			border_style,
		))
	};
	lines.push(bot_border);

	lines
}

/// Mode-sensitive border color for the composer frame.
pub(crate) fn composer_border_color(mode: VimMode, busy: bool) -> Color {
	match mode {
		VimMode::Normal => ACCENT_WARN,
		VimMode::Command => BRAND_VIOLET,
		VimMode::Insert if busy => BRAND_VIOLET,
		VimMode::Insert => BORDER_DIM,
	}
}

/// Top rounded border of the composer box (`╭─ prompt ─── hist 1/4 ─╮`).
pub(crate) fn build_composer_top_border(
	composer: &Composer,
	width: u16,
	busy: bool,
) -> Line<'static> {
	let w = width as usize;
	let border_col = composer_border_color(composer.mode(), busy);
	let border_style = Style::default().fg(border_col);

	let (title, title_color) = match composer.mode() {
		VimMode::Normal => (" prompt · vim ", ACCENT_WARN),
		VimMode::Command => (" ex command ", BRAND_VIOLET),
		VimMode::Insert if busy => (" queue prompt ", BRAND_VIOLET),
		VimMode::Insert => (" prompt ", BRAND_CYAN),
	};

	let right_badge = composer
		.history_position()
		.map(|(idx, total)| format!(" hist {idx}/{total} "))
		.unwrap_or_default();

	let title_w = title.chars().count();
	let right_w = right_badge.chars().count();
	let chrome_w = 4 + title_w + right_w;

	if w <= chrome_w {
		return Line::from(Span::styled(
			format!("╭{}╮", "─".repeat(w.saturating_sub(2))),
			border_style,
		));
	}

	let fill_w = w - chrome_w;
	let mut spans = vec![
		Span::styled("╭─", border_style),
		Span::styled(
			title,
			Style::default()
				.fg(title_color)
				.add_modifier(Modifier::BOLD),
		),
		Span::styled("─".repeat(fill_w), border_style),
	];
	if !right_badge.is_empty() {
		spans.push(Span::styled(right_badge, Style::default().fg(TEXT_MUTED)));
	}
	spans.push(Span::styled("─╮", border_style));
	Line::from(spans)
}

/// Bottom rounded border of the composer box (`╰───────────╯`).
pub(crate) fn build_composer_bottom_border(
	composer: &Composer,
	width: u16,
	busy: bool,
) -> Line<'static> {
	let w = width as usize;
	let border_col = composer_border_color(composer.mode(), busy);
	Line::from(Span::styled(
		format!("╰{}╯", "─".repeat(w.saturating_sub(2))),
		Style::default().fg(border_col),
	))
}

/// Frame a single visual line of the composer inside `│ ... │` padded to exact `width`.
pub(crate) fn frame_composer_line(
	mut inner_spans: Vec<Span<'static>>,
	width: u16,
	border_col: Color,
) -> Line<'static> {
	let w = width as usize;
	let inner_w = w.saturating_sub(4);
	let border_style = Style::default().fg(border_col);

	let used: usize = inner_spans.iter().map(Span::width).sum();
	let mut out = Vec::with_capacity(inner_spans.len() + 3);
	out.push(Span::styled("│ ", border_style));
	out.append(&mut inner_spans);
	if used < inner_w {
		out.push(Span::raw(" ".repeat(inner_w - used)));
	}
	out.push(Span::styled(" │", border_style));
	Line::from(out)
}

/// Build the full-width bottom Lualine/Vim statusline footer bar.
pub(crate) fn build_footer_bar(
	composer: &Composer,
	status: &StatusSnapshot<'_>,
	width: u16,
	extra_hints: &[Span<'static>],
) -> Line<'static> {
	let bg = SURFACE_BAR_BG;
	let mode = composer.mode();
	let busy = status.turn.is_some();

	let mode_bg = match mode {
		VimMode::Insert => BRAND_CYAN,
		VimMode::Normal => ACCENT_WARN,
		VimMode::Command => BRAND_VIOLET,
	};

	let mut left = vec![Span::styled(
		mode.badge_label(),
		Style::default()
			.fg(BADGE_FG_DARK)
			.bg(mode_bg)
			.add_modifier(Modifier::BOLD),
	)];

	if let Some(pending) = composer.pending_keys() {
		left.push(Span::styled(
			format!(" {pending}… "),
			Style::default()
				.fg(ACCENT_WARN)
				.bg(SURFACE_PILL_BG)
				.add_modifier(Modifier::BOLD),
		));
	}

	let center_hints: &[(&str, &str)] = match (mode, busy) {
		(VimMode::Insert, false) => &[
			("Esc", "normal"),
			("Enter", "send"),
			("Alt+Enter", "nl"),
			("Ctrl+P/N", "hist"),
			("/help", "cmds"),
		],
		(VimMode::Insert, true) => &[
			("Esc", "normal"),
			("Ctrl+C", "cancel"),
			("Enter", "queue"),
			("/steer <msg>", "steer"),
			("/queue", "queue mgr"),
			("/tasks", "subagents"),
		],
		(VimMode::Normal, false) => &[
			("i/a/o", "insert"),
			("hjkl/w/b", "move"),
			("dd/cw/y/p", "edit"),
			("u/^R", "undo"),
			(":cmd", "ex"),
			("Enter", "send"),
		],
		(VimMode::Normal, true) => &[
			("Esc/^C", "cancel"),
			("/steer", "steer"),
			("Enter", "queue"),
			("i/a", "insert"),
		],
		(VimMode::Command, _) => &[
			(
				"Enter",
				"exec (:q :w :d :help :tools :v :model :tasks :queue :c)",
			),
			("Esc", "normal"),
		],
	};

	let mut center = Vec::new();
	for (idx, (k, desc)) in center_hints.iter().enumerate() {
		if idx > 0 {
			center.push(Span::styled(" · ", Style::default().fg(BORDER_DIM).bg(bg)));
		} else {
			center.push(Span::styled("  ", Style::default().bg(bg)));
		}
		center.push(Span::styled(
			(*k).to_string(),
			Style::default().fg(TEXT_MUTED).bg(bg),
		));
		center.push(Span::styled(
			format!(" {desc}"),
			Style::default().fg(TEXT_DIM).bg(bg),
		));
	}
	if !extra_hints.is_empty() {
		center.push(Span::styled(" │ ", Style::default().fg(BORDER_DIM).bg(bg)));
		center.extend(extra_hints.iter().cloned());
	}

	let (ln, col) = composer.cursor_line_col();
	let mut right = Vec::new();
	if status.queued_prompts > 0 {
		right.push(Span::styled(
			format!(" queue {} ", status.queued_prompts),
			Style::default()
				.fg(ACCENT_WARN)
				.bg(SURFACE_PILL_BG)
				.add_modifier(Modifier::BOLD),
		));
	}
	right.push(Span::styled(
		format!(" {} ", status.verbosity.label()),
		Style::default().fg(TEXT_BODY).bg(SURFACE_PILL_BG),
	));
	right.push(Span::styled(
		format!(" {ln}:{col} "),
		Style::default()
			.fg(BADGE_FG_DARK)
			.bg(BRAND_INDIGO)
			.add_modifier(Modifier::BOLD),
	));

	compose_bar(left, center, right, width as usize, bg)
}

/// Lay out `left`, optional `center`, and flush-right `right` spans across exact `width` columns.
fn compose_bar(
	left: Vec<Span<'static>>,
	center: Vec<Span<'static>>,
	right: Vec<Span<'static>>,
	width: usize,
	bg: Color,
) -> Line<'static> {
	if width == 0 {
		return Line::default();
	}

	let left_w: usize = left.iter().map(Span::width).sum();
	let right_w: usize = right.iter().map(Span::width).sum();

	if left_w + right_w > width {
		return clip_spans_to_width(left.into_iter().chain(right).collect(), width, bg);
	}

	let gap = width - left_w - right_w;
	let mut out = left;

	if gap > 0 {
		if center.is_empty() {
			out.push(Span::styled(" ".repeat(gap), Style::default().bg(bg)));
		} else {
			let fitted_center = clip_spans_no_pad(center, gap.saturating_sub(1));
			let center_w: usize = fitted_center.iter().map(Span::width).sum();
			out.extend(fitted_center);
			if center_w < gap {
				out.push(Span::styled(
					" ".repeat(gap - center_w),
					Style::default().bg(bg),
				));
			}
		}
	}

	out.extend(right);
	Line::from(out)
}

fn clip_spans_no_pad(spans: Vec<Span<'static>>, max_w: usize) -> Vec<Span<'static>> {
	let mut out = Vec::new();
	let mut used = 0usize;
	for sp in spans {
		if used >= max_w {
			break;
		}
		let w = sp.width();
		if used + w <= max_w {
			used += w;
			out.push(sp);
		} else {
			break;
		}
	}
	out
}

fn clip_spans_to_width(spans: Vec<Span<'static>>, width: usize, bg: Color) -> Line<'static> {
	let mut out = Vec::new();
	let mut used = 0usize;
	for sp in spans {
		if used >= width {
			break;
		}
		let w = sp.width();
		if used + w <= width {
			used += w;
			out.push(sp);
		} else {
			let remain = width - used;
			let mut acc = String::new();
			let mut acc_w = 0usize;
			for ch in sp.content.chars() {
				let cw = Span::raw(ch.to_string()).width();
				if acc_w + cw > remain {
					break;
				}
				acc.push(ch);
				acc_w += cw;
			}
			used += acc_w;
			if !acc.is_empty() {
				out.push(Span::styled(acc, sp.style));
			}
			break;
		}
	}
	if used < width {
		out.push(Span::styled(
			" ".repeat(width - used),
			Style::default().bg(bg),
		));
	}
	Line::from(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tui::state::Verbosity;

	#[test]
	fn header_and_footer_bars_match_exact_terminal_width() {
		let composer = Composer::default();
		let queued_examples = vec!["run cargo test".to_string()];
		let snapshot = StatusSnapshot {
			workspace: "loop-engineering",
			model: "z-ai/glm-5.3",
			tool_count: 16,
			message_count: 4,
			verbosity: Verbosity::Verbose,
			session_cost: 0.00412,
			max_session_cost_usd: None,
			session_tokens: 12_405,
			session_cached_tokens: 0,
			queued_prompts: 1,
			queued_items: &queued_examples,
			active_subagents: 0,
			queued_subagents: 0,
			completed_subagents: 0,
			unverified_files: 2,
			turn: None,
		};

		for width in [42u16, 80, 120] {
			let hdr = build_header_bar(&snapshot, width, 3);
			let ftr = build_footer_bar(&composer, &snapshot, width, &[]);
			let top = build_composer_top_border(&composer, width, false);
			let bot = build_composer_bottom_border(&composer, width, false);

			assert_eq!(hdr.width(), width as usize);
			assert_eq!(ftr.width(), width as usize);
			assert_eq!(top.width(), width as usize);
			assert_eq!(bot.width(), width as usize);
		}
	}

	#[test]
	fn queued_prompts_drawer_and_orchestrator_badge_render_cleanly() {
		let queued = vec!["cargo test".to_string(), "refactor find_symbol".to_string()];
		let drawer = build_queued_prompts_drawer(&queued, 80);
		assert_eq!(drawer.len(), 4); // top, prompt 1, prompt 2, bottom
		for line in &drawer {
			assert_eq!(line.width(), 80);
		}

		let orchestrator_snapshot = StatusSnapshot {
			workspace: "loop-engineering",
			model: "moonshotai/kimi-k3.1-pro",
			tool_count: 20,
			message_count: 5,
			verbosity: Verbosity::Verbose,
			session_cost: 0.05,
			max_session_cost_usd: Some(5.0),
			session_tokens: 15_000,
			session_cached_tokens: 4_500,
			queued_prompts: 2,
			queued_items: &queued,
			active_subagents: 3,
			queued_subagents: 0,
			completed_subagents: 0,
			unverified_files: 0,
			turn: None,
		};
		let hdr = build_header_bar(&orchestrator_snapshot, 100, 0);
		assert_eq!(hdr.width(), 100);
		let formatted = hdr.to_string();
		assert!(formatted.contains("ORCHESTRATOR"));
		assert!(formatted.contains("3 subagent(s)"));
	}
}
