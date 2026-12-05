//! `refinery bench`: small, reproducible timings of the harness's own hot paths.
//!
//! Every benchmark runs against the current workspace (the process's working directory, which
//! the tools resolve as [`WORKSPACE_ROOT`]) and exercises only code that ships in this crate:
//! tool mounting, grep, `read_file`, `file_outline`, the line diff, line-hash anchors, history
//! pruning, convoy validation, TUI markdown rendering, and context token estimation. There is
//! no model in the loop, no network, and no new dependency; the harness is a sorted
//! `Vec<Duration>` plus a median and a nearest-rank p95.

use std::{
	collections::BTreeMap,
	fs,
	hint::black_box,
	path::{Path, PathBuf},
	time::{Duration, Instant},
};

use rig::{
	message::{Message, ProviderCallId, ToolName, ToolResult, ToolResultContent, UserContent},
	tool::{Tool, ToolContext},
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::loop_v1::{
	agent::{
		context_estimate::{estimate_context_accounting, estimate_system_prompt_cost},
		prune::{PruneOptions, prune_messages_with_options},
	},
	memory::{Kind, RecallArgs, Scope, Store, recall_in},
	model::ModelSpec,
	swarm::convoy::{ConvoyTaskSpec, validate_convoy_specs},
	tools::{
		ToolRegistry,
		diff::{DiffStatus, FileDiff, build_hunks, compute_line_diff},
		fs_read::{ReadFile, ReadFileArgs},
		grep::grep_compact,
		outline::{FileOutline, FileOutlineArgs},
		workspace::{WORKSPACE_ROOT, line_hash, split_file_lines},
	},
	tui::render::{markdown_to_owned_lines, wrap_lines_to_rows},
};

/// Directories never walked when collecting the workspace's Rust files.
const BENCH_SKIPPED_DIRS: &[&str] = &[".git", "target"];
/// Width the transcript renderer wraps the fixture document into.
const BENCH_RENDER_WIDTH: u16 = 110;
/// How much of the largest file the diff is given. This many lines, changed as the benchmark
/// changes them, stay under the diff's own cell cap, so what is timed is the edit script and not
/// the whole-file fallback a larger input takes.
const BENCH_DIFF_LINES: usize = 1_800;

/// `refinery bench [--json] [--quick]`: time the harness's own code paths on the current
/// workspace. Exit code 0 on success, 1 on a usage error or a failed run.
pub fn run_bench_cli(args: &[String]) -> i32 {
	let mut json_output = false;
	let mut quick = false;
	for arg in args {
		match arg.as_str() {
			"--json" => json_output = true,
			"--quick" => quick = true,
			"--help" | "-h" | "help" => {
				println!("usage: refinery bench [--json] [--quick]");
				println!();
				println!(
					"Times the harness's own code paths (tool mounting, grep, read_file, file_outline, diff,"
				);
				println!(
					"line anchors, history pruning, convoy validation, markdown rendering, token estimation)"
				);
				println!(
					"against the current workspace. No model, no network, no credentials."
				);
				println!(
					"  --json   print one JSON object with the same numbers, times in microseconds"
				);
				println!(
					"  --quick  shorter calibration target, so fewer iterations per benchmark"
				);
				return 0;
			}
			other => {
				eprintln!(
					"unknown bench argument `{other}`; usage: refinery bench [--json] [--quick]"
				);
				return 1;
			}
		}
	}
	match run_all_benchmarks(quick) {
		Ok(report) => {
			if json_output {
				println!("{}", report.to_json_pretty());
			} else {
				report.print_table();
			}
			0
		}
		Err(error) => {
			eprintln!("bench failed: {error}");
			1
		}
	}
}

/// One benchmark's numbers, or the note explaining why it was skipped.
struct BenchRun {
	name: &'static str,
	work: Vec<(&'static str, u64)>,
	iterations: usize,
	median: Duration,
	p95: Duration,
	note: Option<String>,
}

impl BenchRun {
	/// A benchmark that could not run on this workspace, kept as a one-line note.
	fn skipped(name: &'static str, note: String) -> Self {
		Self {
			name,
			work: Vec::new(),
			iterations: 0,
			median: Duration::ZERO,
			p95: Duration::ZERO,
			note: Some(note),
		}
	}
}

/// The full run: workspace facts, the fixed system-prompt cost, and every benchmark row.
struct BenchReport {
	workspace: PathBuf,
	quick: bool,
	rust_files: usize,
	rust_lines: usize,
	system_prompt_tokens: usize,
	runs: Vec<BenchRun>,
}

impl BenchReport {
	fn print_table(&self) {
		println!(
			"refinery bench - {} ({} Rust files, {} lines{})",
			self.workspace.display(),
			self.rust_files,
			self.rust_lines,
			if self.quick { ", quick" } else { "" },
		);
		let name_w = self
			.runs
			.iter()
			.map(|run| run.name.len())
			.max()
			.unwrap_or(9)
			.max(9);
		let work_texts: Vec<String> = self
			.runs
			.iter()
			.map(|run| match &run.note {
				Some(note) => format!("skipped: {note}"),
				None => run
					.work
					.iter()
					.map(|(unit, value)| format!("{value} {unit}"))
					.collect::<Vec<_>>()
					.join(", "),
			})
			.collect();
		let work_w = work_texts
			.iter()
			.map(|text| text.chars().count())
			.max()
			.unwrap_or(4)
			.max(4);
		let iter_w = self
			.runs
			.iter()
			.map(|run| run.iterations.to_string().len())
			.max()
			.unwrap_or(5)
			.max(5);
		println!();
		println!(
			"{:<name_w$}  {:<work_w$}  {:>iter_w$}  {:>9}  {:>9}",
			"benchmark", "work", "iters", "median", "p95"
		);
		for (run, work) in self.runs.iter().zip(&work_texts) {
			let (median, p95) = match run.note {
				Some(_) => ("-".to_string(), "-".to_string()),
				None => (format_duration(run.median), format_duration(run.p95)),
			};
			println!(
				"{:<name_w$}  {:<work_w$}  {:>iter_w$}  {:>9}  {:>9}",
				run.name, work, run.iterations, median, p95
			);
		}
		println!();
		println!(
			"system prompt + tool schemas: {} tokens (fixed, not timed)",
			self.system_prompt_tokens
		);
	}

	fn to_json_pretty(&self) -> String {
		let benchmarks: Vec<Value> = self
			.runs
			.iter()
			.map(|run| {
				let work: BTreeMap<&str, u64> = run.work.iter().copied().collect();
				json!({
					"name": run.name,
					"work": work,
					"iterations": run.iterations,
					"median_us": run.note.is_none().then(|| duration_us(run.median)),
					"p95_us": run.note.is_none().then(|| duration_us(run.p95)),
					"note": run.note,
				})
			})
			.collect();
		let value = json!({
			"schema_version": 1,
			"workspace": self.workspace.display().to_string(),
			"quick": self.quick,
			"rust_files": self.rust_files,
			"rust_lines": self.rust_lines,
			"system_prompt_tokens": self.system_prompt_tokens,
			"benchmarks": benchmarks,
		});
		serde_json::to_string_pretty(&value).unwrap_or_else(|_| {
			"{\"schema_version\":1,\"error\":\"serialization failed\"}".to_string()
		})
	}
}

fn run_all_benchmarks(quick: bool) -> Result<BenchReport, String> {
	let rt = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.map_err(|error| format!("tokio runtime: {error}"))?;

	let root = WORKSPACE_ROOT.clone();
	let files = collect_rust_files(&root);
	let mut texts: Vec<String> = Vec::new();
	let mut largest_index = None;
	let mut largest_bytes = 0usize;
	for path in &files {
		if let Ok(text) = fs::read_to_string(path) {
			if text.len() > largest_bytes {
				largest_bytes = text.len();
				largest_index = Some(texts.len());
			}
			texts.push(text);
		}
	}
	// The lines are borrowed from `texts`, which stays put for the rest of the run.
	let lines: Vec<&str> = texts
		.iter()
		.flat_map(|text| split_file_lines(text).lines)
		.collect();
	let largest = largest_index.map(|index| {
		let split = split_file_lines(&texts[index]);
		(
			files[index]
				.strip_prefix(&root)
				.unwrap_or(&files[index])
				.display()
				.to_string(),
			split.lines.len(),
			split.lines,
		)
	});

	let history = synthetic_history();
	let system_prompt_tokens = estimate_system_prompt_cost().tokens;

	let mut runs = Vec::new();
	push_run(&mut runs, "mount", bench_mount(quick));
	push_run(&mut runs, "grep", bench_grep(quick));
	match &largest {
		Some((rel, total_lines, _)) => {
			push_run(
				&mut runs,
				"read_file",
				bench_read_file(&rt, rel, *total_lines, quick),
			);
			push_run(
				&mut runs,
				"file_outline",
				bench_file_outline(&rt, rel, quick),
			);
		}
		None => {
			push_run(
				&mut runs,
				"read_file",
				Err("no Rust files in workspace".to_string()),
			);
			push_run(
				&mut runs,
				"file_outline",
				Err("no Rust files in workspace".to_string()),
			);
		}
	}
	match &largest {
		Some((rel, _, file_lines)) => {
			let diff_lines = file_lines.len().min(BENCH_DIFF_LINES);
			push_run(
				&mut runs,
				"diff",
				bench_diff(&file_lines[..diff_lines], rel, quick),
			);
		}
		None => push_run(
			&mut runs,
			"diff",
			Err("no Rust files in workspace".to_string()),
		),
	}
	push_run(&mut runs, "anchors", bench_anchors(&lines, quick));
	push_run(&mut runs, "prune", bench_prune(&history, quick));
	push_run(&mut runs, "convoy", bench_convoy(quick));
	push_run(&mut runs, "render", bench_render(quick));
	push_run(&mut runs, "tokens", bench_tokens(&history, quick));
	push_run(&mut runs, "recall", bench_recall(&rt, quick));

	Ok(BenchReport {
		workspace: root,
		quick,
		rust_files: files.len(),
		rust_lines: lines.len(),
		system_prompt_tokens,
		runs,
	})
}

fn push_run(runs: &mut Vec<BenchRun>, name: &'static str, result: Result<BenchRun, String>) {
	runs.push(result.unwrap_or_else(|note| BenchRun::skipped(name, note)));
}

/// Collect every workspace `*.rs` file below the root, skipping VCS and build directories.
fn collect_rust_files(root: &Path) -> Vec<PathBuf> {
	let mut files = Vec::new();
	collect_rust_files_in(root, &mut files);
	files.sort();
	files
}

fn collect_rust_files_in(dir: &Path, files: &mut Vec<PathBuf>) {
	let Ok(entries) = fs::read_dir(dir) else {
		return;
	};
	let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
	entries.sort_by_key(|entry| entry.file_name());
	for entry in entries {
		let Ok(file_type) = entry.file_type() else {
			continue;
		};
		let path = entry.path();
		if file_type.is_dir() {
			let name = entry.file_name().to_string_lossy().to_string();
			if name.starts_with('.') || BENCH_SKIPPED_DIRS.contains(&name.as_str()) {
				continue;
			}
			collect_rust_files_in(&path, files);
		} else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
			files.push(path);
		}
	}
}

/// Time a benchmark: the first call is the warm-up and the calibration sample, then the
/// iteration count is picked so the timed section spends roughly 0.3-1 s in the closure
/// (less with `--quick`), with every iteration timed separately.
fn measure<F, T>(mut f: F, quick: bool) -> (T, usize, Vec<Duration>)
where
	F: FnMut() -> T,
{
	let start = Instant::now();
	let warm = f();
	let single = start.elapsed().max(Duration::from_nanos(1));
	let target = if quick {
		Duration::from_millis(120)
	} else {
		Duration::from_millis(500)
	};
	let iterations = (target.as_nanos() / single.as_nanos()).clamp(5, 8_192) as usize;
	let mut samples = Vec::with_capacity(iterations);
	for _ in 0..iterations {
		let start = Instant::now();
		f();
		samples.push(start.elapsed());
	}
	(warm, iterations, samples)
}

/// Sort `samples` and return the median (the upper middle for an even count) and the p95 by
/// the nearest-rank method.
fn median_and_p95(samples: &mut [Duration]) -> (Duration, Duration) {
	samples.sort();
	let median = samples[samples.len() / 2];
	let p95 = samples[(samples.len() * 95).div_ceil(100).saturating_sub(1)];
	(median, p95)
}

fn duration_us(duration: Duration) -> f64 {
	duration.as_nanos() as f64 / 1_000.0
}

/// Human-readable duration for the table: us below a millisecond, ms below a second.
fn format_duration(duration: Duration) -> String {
	let us = duration_us(duration);
	if us < 1_000.0 {
		format!("{us:.0} us")
	} else if us < 1_000_000.0 {
		format!("{:.2} ms", us / 1_000.0)
	} else {
		format!("{:.2} s", us / 1_000.0)
	}
}

fn finish_run(
	name: &'static str,
	work: Vec<(&'static str, u64)>,
	iterations: usize,
	mut samples: Vec<Duration>,
) -> BenchRun {
	let (median, p95) = median_and_p95(&mut samples);
	BenchRun {
		name,
		work,
		iterations,
		median,
		p95,
		note: None,
	}
}

/// One `recall` over a thousand notes. Two hold every word of the search and four hundred hold
/// two of them, so what it returns is ranked twice: by every word, then by pairs.
fn bench_recall(rt: &Runtime, quick: bool) -> Result<BenchRun, String> {
	let dir =
		std::env::temp_dir().join(format!("refinery-bench-memory-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	let filled = rt.block_on(async {
		let store = Store::open(&dir.join("memory.db"), "/bench")
			.await
			.map_err(|error| format!("memory file: {error}"))?;
		for index in 0..1_000_u32 {
			let text = match index {
				500 | 501 => format!("run cargo test before every commit {index}"),
				index if index % 5 == 0 => {
					format!("the commit message for change {index} says why")
				}
				index if index % 5 == 1 => {
					format!("test {index} fails until the commit is amended")
				}
				index if index % 5 == 2 => {
					format!("cargo test {index} is slow on a cold target")
				}
				_ => format!("release {index} notes are in the docs"),
			};
			store
				.remember(Scope::Workspace, Kind::Fact, &text, "bench")
				.await
				.map_err(|error| format!("a note: {error}"))?;
		}
		Ok::<_, String>(store)
	});
	let store = filled?;
	let args = RecallArgs {
		query: "cargo test commit".to_string(),
		limit: Some(5),
		kind: None,
	};
	let (found, iterations, samples) = measure(
		|| {
			black_box(
				rt.block_on(recall_in(&args, &store))
					.map(|out| out.lines().filter(|line| line.starts_with('#')).count()),
			)
		},
		quick,
	);
	Ok(finish_run(
		"recall",
		vec![("notes", 1_000), ("found", found.unwrap_or(0) as u64)],
		iterations,
		samples,
	))
}

/// Building the native-only registry: no MCP servers, no child process, thirty-seven tool mounts.
fn bench_mount(quick: bool) -> Result<BenchRun, String> {
	let mounted = ToolRegistry::new_lazy(&[]).server.snapshot().len() as u64;
	let (_, iterations, samples) = measure(
		|| {
			let registry = ToolRegistry::new_lazy(&[]);
			black_box(&registry);
		},
		quick,
	);
	Ok(finish_run(
		"mount",
		vec![("tools", mounted)],
		iterations,
		samples,
	))
}

/// Compact grep for `fn ` over the workspace's `src` directory, at the tool's cap of 200 matches:
/// the most one call can return, so the walk is stopped by the cap and by nothing else.
fn bench_grep(quick: bool) -> Result<BenchRun, String> {
	let warm = grep_compact(
		"fn ".to_string(),
		Some("src".to_string()),
		None,
		None,
		None,
		None,
		Some(200),
		Some(true),
	)
	.map_err(|error| format!("grep over src: {error}"))?;
	let (matches, files) = parse_grep_header(&warm);
	let (_, iterations, samples) = measure(
		|| {
			black_box(
				grep_compact(
					"fn ".to_string(),
					Some("src".to_string()),
					None,
					None,
					None,
					None,
					Some(200),
					Some(true),
				)
				.map(|out| out.lines().count()),
			)
		},
		quick,
	);
	Ok(finish_run(
		"grep",
		vec![("matches", matches), ("files", files)],
		iterations,
		samples,
	))
}

/// Read `N matches across M files` out of the grep header line.
fn parse_grep_header(output: &str) -> (u64, u64) {
	let parts: Vec<&str> = output
		.lines()
		.next()
		.unwrap_or("")
		.split_whitespace()
		.collect();
	let matches = parts
		.get(1)
		.and_then(|value| value.parse().ok())
		.unwrap_or(0);
	let files = parts
		.get(4)
		.and_then(|value| value.parse().ok())
		.unwrap_or(0);
	(matches, files)
}

/// One full `read_file` span of the workspace's largest Rust file through rig's `Tool` trait.
fn bench_read_file(
	rt: &Runtime,
	rel: &str,
	total_lines: usize,
	quick: bool,
) -> Result<BenchRun, String> {
	let args: ReadFileArgs = serde_json::from_value(json!({
		"file": rel,
		"ranges": [[1, total_lines]],
	}))
	.map_err(|error| format!("read_file arguments: {error}"))?;
	let warm = {
		let mut ctx = ToolContext::default();
		rt.block_on(ReadFile.call(&mut ctx, args.clone()))
			.map_err(|error| format!("read_file on {rel}: {error}"))?
	};
	let (_, iterations, samples) = measure(
		|| {
			let mut ctx = ToolContext::default();
			black_box(
				rt.block_on(ReadFile.call(&mut ctx, args.clone()))
					.map(|out| out.len()),
			)
		},
		quick,
	);
	Ok(finish_run(
		"read_file",
		vec![("lines", total_lines as u64), ("bytes", warm.len() as u64)],
		iterations,
		samples,
	))
}

/// One structural outline of the workspace's largest Rust file through rig's `Tool` trait.
fn bench_file_outline(rt: &Runtime, rel: &str, quick: bool) -> Result<BenchRun, String> {
	let args: FileOutlineArgs = serde_json::from_value(json!({ "file": rel }))
		.map_err(|error| format!("file_outline arguments: {error}"))?;
	let warm = {
		let mut ctx = ToolContext::default();
		rt.block_on(FileOutline.call(&mut ctx, args.clone()))
			.map_err(|error| format!("file_outline on {rel}: {error}"))?
	};
	let outline_lines = warm.lines().count() as u64;
	let (_, iterations, samples) = measure(
		|| {
			let mut ctx = ToolContext::default();
			black_box(
				rt.block_on(FileOutline.call(&mut ctx, args.clone()))
					.map(|out| out.len()),
			)
		},
		quick,
	);
	Ok(finish_run(
		"file_outline",
		vec![("lines", outline_lines)],
		iterations,
		samples,
	))
}

/// Line diff between as much of the largest file as [`BENCH_DIFF_LINES`] takes and a copy of it
/// with every 25th line changed and every 100th deleted, then hunk building and unified
/// rendering.
fn bench_diff(old_lines: &[&str], rel: &str, quick: bool) -> Result<BenchRun, String> {
	let new_lines: Vec<String> = old_lines
		.iter()
		.enumerate()
		.filter_map(|(idx, line)| {
			let number = idx + 1;
			if number % 100 == 0 {
				None
			} else if number % 25 == 0 {
				Some(format!("{line} // bench"))
			} else {
				Some((*line).to_string())
			}
		})
		.collect();
	let new_refs: Vec<&str> = new_lines.iter().map(String::as_str).collect();
	let (warm_render, iterations, samples) = measure(
		|| {
			let ops = compute_line_diff(old_lines, &new_refs);
			let (hunks, insertions, deletions) = build_hunks(&ops, 3);
			let file_diff = FileDiff {
				path: rel.to_string(),
				status: DiffStatus::Modified,
				insertions,
				deletions,
				hunks,
			};
			let rendered = file_diff.render_unified();
			black_box(rendered.len());
			rendered
		},
		quick,
	);
	let hunks = warm_render
		.lines()
		.filter(|line| line.starts_with("@@"))
		.count() as u64;
	Ok(finish_run(
		"diff",
		vec![
			("hunks", hunks),
			("lines", warm_render.lines().count() as u64),
			("bytes", warm_render.len() as u64),
		],
		iterations,
		samples,
	))
}

/// One-byte FNV line hashes over every line of every workspace Rust file; the lines are
/// collected once, outside the timed section.
fn bench_anchors(lines: &[&str], quick: bool) -> Result<BenchRun, String> {
	let (_, iterations, samples) = measure(
		|| {
			let mut acc = 0u8;
			for line in lines {
				acc ^= line_hash(line).0;
			}
			black_box(acc)
		},
		quick,
	);
	Ok(finish_run(
		"anchors",
		vec![("lines", lines.len() as u64)],
		iterations,
		samples,
	))
}

/// The standard pruning pass over a synthetic history of about 400 messages.
fn bench_prune(history: &[Message], quick: bool) -> Result<BenchRun, String> {
	let opts = PruneOptions::standard(4);
	let (_, iterations, samples) = measure(
		|| {
			let (pruned, stats) = prune_messages_with_options(history, &opts);
			black_box(pruned.len() + stats.tool_results_pruned)
		},
		quick,
	);
	Ok(finish_run(
		"prune",
		vec![("messages", history.len() as u64)],
		iterations,
		samples,
	))
}

/// DAG and `touch_paths` validation over 200 tasks with pairwise-disjoint path scopes.
fn bench_convoy(quick: bool) -> Result<BenchRun, String> {
	let specs = synthetic_convoy_specs();
	validate_convoy_specs(&specs)
		.map_err(|error| format!("convoy fixture invalid: {error}"))?;
	let (_, iterations, samples) =
		measure(|| black_box(validate_convoy_specs(&specs).is_ok()), quick);
	Ok(finish_run(
		"convoy",
		vec![("tasks", specs.len() as u64)],
		iterations,
		samples,
	))
}

fn synthetic_convoy_specs() -> Vec<ConvoyTaskSpec> {
	(1..=200)
		.map(|index| ConvoyTaskSpec {
			id: format!("task-{index}"),
			title: format!("Task {index}"),
			prompt: format!("Investigate area {index} and report findings."),
			role: None,
			depends_on: Vec::new(),
			touch_paths: vec![
				format!("crates/task{index}/src"),
				format!("crates/task{index}/tests"),
			],
			acceptance_filter: None,
			model: None,
			max_turns: None,
			contract: None,
			autonomy: None,
			tool_policy: None,
		})
		.collect()
}

/// Markdown-to-lines flattening plus row wrapping of a ~200-line fixture document.
fn bench_render(quick: bool) -> Result<BenchRun, String> {
	let md = synthetic_markdown();
	let (warm_rows, iterations, samples) = measure(
		|| {
			let lines = markdown_to_owned_lines(&md, BENCH_RENDER_WIDTH);
			let rows = wrap_lines_to_rows(&lines, BENCH_RENDER_WIDTH);
			black_box(rows.len())
		},
		quick,
	);
	Ok(finish_run(
		"render",
		vec![("rows", warm_rows as u64)],
		iterations,
		samples,
	))
}

fn synthetic_markdown() -> String {
	let mut md = String::from(
		"# Bench fixture\n\nA synthetic transcript with every Markdown block the renderer knows.\n\n",
	);
	for section in 0..10 {
		md.push_str(&format!("## Section {section}: findings\n\n"));
		md.push_str(
			"A short paragraph with `inline code`, **emphasis**, and a short list:\n\n",
		);
		md.push_str(
			"- first item mentioning `src/loop_v1/bench.rs`\n- second item long enough to wrap across the row budget on a narrow terminal\n",
		);
		md.push_str("  - nested item one level deeper\n\n");
		md.push_str("| step | status | notes |\n|------|--------|-------|\n");
		for step in 0..5 {
			md.push_str(&format!("| step {step} | ok | nothing remarkable |\n"));
		}
		md.push_str("\n```rust\nfn sample() -> u32 {\n\t42\n}\n```\n\n");
	}
	md
}

/// Full context accounting (history analysis, active tool schemas, system prompt) over the
/// synthetic history. The system-prompt cost itself is reported once as a fixed number.
fn bench_tokens(history: &[Message], quick: bool) -> Result<BenchRun, String> {
	let model = ModelSpec::default();
	let (warm_tokens, iterations, samples) = measure(
		|| {
			black_box(
				estimate_context_accounting(history, None, &model).total_estimated_tokens,
			)
		},
		quick,
	);
	Ok(finish_run(
		"tokens",
		vec![("tokens", warm_tokens as u64)],
		iterations,
		samples,
	))
}

/// About 400 messages alternating user text, assistant text, and a few-KB tool result, built
/// with the same message shapes the prune tests use.
fn synthetic_history() -> Vec<Message> {
	const TOOL_OUTPUT_BYTES: usize = 4 * 1024;
	const TURNS: usize = 134;
	let mut messages = Vec::with_capacity(TURNS * 3);
	for index in 0..TURNS {
		messages.push(Message::user(format!(
			"fix issue {index} in the parser module and keep the tests green"
		)));
		messages.push(Message::assistant(format!(
			"Reading the relevant span for issue {index} before patching."
		)));
		messages.push(Message::User {
			content: vec![UserContent::ToolResult(ToolResult {
				call: ProviderCallId::new(format!("call_{index}"))
					.expect("valid call id")
					.into(),
				name: ToolName::new("read_file").expect("valid tool name"),
				content: vec![ToolResultContent::text(synthetic_tool_output(
					index,
					TOOL_OUTPUT_BYTES,
				))],
				is_error: false,
			})],
		});
	}
	messages
}

/// Anchored `read_file`-shaped filler text of roughly `target_bytes` bytes.
fn synthetic_tool_output(index: usize, target_bytes: usize) -> String {
	let mut out = format!("file: src/sample_{index}.rs rev=bench000\n");
	let mut line = 1usize;
	while out.len() < target_bytes {
		out.push_str(&format!(
			"{line}#fn sample_{index}_{line}() {{ let value = {line} * 2; }}\n"
		));
		line += 1;
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn median_and_p95_take_nearest_ranks() {
		let mut five = vec![
			Duration::from_millis(9),
			Duration::from_millis(1),
			Duration::from_millis(5),
			Duration::from_millis(3),
			Duration::from_millis(100),
		];
		let (median, p95) = median_and_p95(&mut five);
		assert_eq!(median, Duration::from_millis(5));
		assert_eq!(p95, Duration::from_millis(100));
	}

	#[test]
	fn median_and_p95_track_twenty_ordered_samples() {
		let mut twenty: Vec<Duration> = (1..=20).map(Duration::from_millis).collect();
		let (median, p95) = median_and_p95(&mut twenty);
		assert_eq!(median, Duration::from_millis(11));
		assert_eq!(p95, Duration::from_millis(19));
	}
}
