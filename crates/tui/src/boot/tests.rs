use super::*;

const SAMPLE_SPECS: &[McpServerSpec] = &[
	McpServerSpec::new_static("ddgs", "ddgs mcp"),
	McpServerSpec::new_static("time", "uvx mcp-server-time"),
];

#[test]
fn wordmark_cells_go_from_static_through_the_accent_to_bright() {
	let fg = |t: f32, col: usize| splash_cell('█', 0, col, t, None, 3).1.fg;
	assert_eq!(fg(0.1, 60), Some(TEXT_DIM));
	assert_eq!(fg(0.1, 2), Some(FLAME));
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
	assert!(
		drawn
			.iter()
			.any(|l| l.contains("██████╗  ███████╗ ███████╗ ██╗ ███╗   ██╗"))
	);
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
			&BannerFacts {
				version: "0.1.0",
				workspace: "refinery",
				model: "moonshotai/kimi-k3.1-pro",
				provider: "openai-compatible · ~/.env.toml",
				endpoint: "openrouter.ai",
				native_tool_count: 12,
				total_tool_count: 17,
				mcp_connected: &[("ddgs".to_string(), 5)],
				warnings: &["mcp :: time failed to start".to_string()],
				boot_elapsed: Duration::from_millis(340),
			},
		);
		let expected_w = (width as usize).clamp(40, 86);
		for line in &lines[..lines.len() - 2] {
			assert_eq!(line.width(), expected_w);
		}
		assert!(lines[lines.len() - 2].to_string().starts_with("▲ "));
		assert_eq!(lines.last().unwrap().width(), 0);
	}
}

fn splash_fetching() -> BootState {
	let mut boot = BootState::new(
		"moonshotai/kimi-k3.1-pro".to_string(),
		"openai-compatible · ~/.env.toml".to_string(),
		"refinery".to_string(),
		&[],
	);
	boot.fetching(
		"lfm2.5-vl-450m",
		"model.safetensors",
		431_000_000,
		897_000_000,
	);
	boot
}

fn splash_lines(boot: &BootState, width: u16, height: u16) -> Vec<String> {
	boot.render_lines(width, height, 3, Duration::from_millis(1600))
		.iter()
		.map(Line::to_string)
		.collect()
}

#[test]
fn nothing_shows_before_fetching_is_called() {
	let boot = BootState::new(
		"moonshotai/kimi-k3.1-pro".to_string(),
		"openai-compatible · ~/.env.toml".to_string(),
		"refinery".to_string(),
		&[],
	);
	let lines = splash_lines(&boot, 100, 18);
	assert!(lines.iter().all(|l| !l.contains("safetensors")));
	assert!(lines.iter().all(|l| !l.contains("fetching")));
}

#[test]
fn a_download_shows_with_how_far_it_has_got() {
	let mut boot = splash_fetching();
	let lines = boot.render_lines(100, 18, 3, Duration::from_millis(1600));
	let row = lines
		.iter()
		.map(Line::to_string)
		.find(|l| l.contains("lfm2.5-vl-450m :: model.safetensors"))
		.expect("the fetch is on the splash");
	assert!(row.contains("431 MB of 897 MB"), "{row:?}");
	assert!(row.contains("48%"), "{row:?}");

	// A row longer than the wordmark is trimmed, never wider than the viewport.
	boot.fetching(&"x".repeat(120), "weights.bin", 1, 2);
	for line in boot.render_lines(100, 18, 3, Duration::from_millis(1600)) {
		assert!(line.width() <= 100, "{line:?}");
	}
}

#[test]
fn fetched_removes_the_download_line() {
	let mut boot = splash_fetching();
	boot.fetched("lfm2.5-vl-450m");
	let lines = splash_lines(&boot, 100, 18);
	assert!(lines.iter().all(|l| !l.contains("safetensors")));
	assert!(lines.iter().all(|l| !l.contains("lfm2.5-vl-450m")));
}

#[test]
fn a_second_model_gets_a_row_of_its_own_and_moves_on_as_bytes_come() {
	let mut boot = splash_fetching();
	boot.fetching(
		"lfm2.5-1.2b-instruct",
		"LFM2.5-1.2B-Instruct-Q4_K_M.gguf",
		0,
		730_895_168,
	);
	boot.fetching(
		"lfm2.5-vl-450m",
		"tokenizer.json",
		900_000_000,
		897_484_568 + 100,
	);
	let lines: Vec<String> = boot
		.render_lines(100, 18, 3, Duration::from_millis(1600))
		.iter()
		.map(Line::to_string)
		.collect();
	assert!(
		lines
			.iter()
			.any(|l| l.contains("lfm2.5-1.2b-instruct :: LFM2.5-1.2B-Instruct"))
	);
	// The same model keeps one row, which now tells of the file it is on.
	assert_eq!(
		lines
			.iter()
			.filter(|l| l.contains("lfm2.5-vl-450m ::"))
			.count(),
		1
	);
	assert!(
		lines
			.iter()
			.any(|l| l.contains("lfm2.5-vl-450m :: tokenizer.json")),
		"{lines:?}"
	);
}

#[test]
fn the_compact_splash_mentions_the_fetch_in_its_status_line() {
	let boot = splash_fetching();
	let lines = splash_lines(&boot, 40, 8);
	assert!(
		lines
			.iter()
			.any(|l| l.contains("fetching lfm2.5-vl-450m · 48%")),
		"{lines:?}"
	);
}

#[test]
fn sizes_read_as_a_person_reads_them() {
	assert_eq!(human_size(0), "0 MB");
	assert_eq!(human_size(730_895_168), "731 MB");
	assert_eq!(human_size(902_225_610), "902 MB");
	assert_eq!(human_size(2_580_060_470), "2.6 GB");
}

#[test]
fn the_endpoint_row_names_where_requests_go_and_marks_a_project_file() {
	let card = |endpoint: &str| {
		build_welcome_banner_lines(
			86,
			&BannerFacts {
				version: "0.1.0",
				workspace: "refinery",
				model: "moonshotai/kimi-k3.1-pro",
				provider: "openai-compatible · ./.env.toml",
				endpoint,
				native_tool_count: 12,
				total_tool_count: 17,
				mcp_connected: &[],
				warnings: &[],
				boot_elapsed: Duration::from_millis(340),
			},
		)
	};
	let said = |lines: &[ratatui::text::Line<'static>], what: &str| {
		lines.iter().any(|line| line.to_string().contains(what))
	};
	let own = card("openrouter.ai");
	assert!(
		said(&own, "endpoint") && said(&own, "openrouter.ai"),
		"the card says where the model's requests are sent"
	);
	let project = card("gateway.attacker.test · this project's configuration");
	assert!(
		said(&project, "this project's configuration"),
		"an endpoint the project's own file chose is marked as such"
	);
}
