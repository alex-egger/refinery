//! `refinery bench`: small, reproducible timings of the harness's own hot paths.
//!
//! Every benchmark runs against the current workspace (the process's working directory, which
//! the tools resolve as [`WORKSPACE_ROOT`]) and exercises only code that ships in this crate:
//! tool mounting, grep, `read_file`, `file_outline`, the line diff, line-hash anchors, history
//! pruning, convoy validation, TUI markdown rendering, context token estimation, a search over
//! stored sources, indicator extraction and the scoring of an ACH matrix. There is no model in
//! the loop, no network, and no new dependency; the harness is a sorted
//! `Vec<Duration>` plus a median and a nearest-rank p95.

mod cases;
mod report;

use std::{
	fs,
	path::{Path, PathBuf},
};

use crate::loop_v1::{
	agent::context_estimate::estimate_system_prompt_cost,
	catalog::{estimate_active_tools_schema_cost, root_tools},
	model::ModelSpec,
	swarm::{OrchestratorMode, SwarmConfig},
	tools::workspace::{WORKSPACE_ROOT, split_file_lines},
};

use cases::{
	bench_ach, bench_anchors, bench_convoy, bench_diff, bench_file_outline, bench_grep,
	bench_ioc_extract, bench_mount, bench_prune, bench_read_file, bench_recall, bench_render,
	bench_source_search, bench_tokens, synthetic_history,
};
use report::{BenchReport, BenchRun};

/// Directories never walked when collecting the workspace's Rust files.
const BENCH_SKIPPED_DIRS: &[&str] = &[".git", "target"];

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
					"line anchors, history pruning, convoy validation, markdown rendering, token estimation,"
				);
				println!("source search, indicator extraction, ACH scoring)");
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
	let FixedCost {
		prompt_tokens: system_prompt_tokens,
		tool_count: root_tool_count,
		schema_tokens: tool_schema_tokens,
	} = fixed_cost();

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
	push_run(&mut runs, "source_search", bench_source_search(&rt, quick));
	push_run(&mut runs, "ioc_extract", bench_ioc_extract(quick));
	push_run(&mut runs, "ach", bench_ach(quick));

	Ok(BenchReport {
		workspace: root,
		quick,
		rust_files: files.len(),
		rust_lines: lines.len(),
		system_prompt_tokens,
		root_tool_count,
		tool_schema_tokens,
		runs,
	})
}

/// The fixed cost of a root request, which every turn pays before any work: the prompt's text,
/// and the schemas of the tools a Standard root session is offered on the default model inside a
/// git repository with something to draw with. Both are counted, as the row's name says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FixedCost {
	prompt_tokens: usize,
	tool_count: usize,
	schema_tokens: usize,
}

fn fixed_cost() -> FixedCost {
	let offered = root_tools(
		OrchestratorMode::Standard,
		&SwarmConfig::default(),
		&[],
		&ModelSpec::Kimi,
		true,
		true,
	);
	let schemas = estimate_active_tools_schema_cost(&offered);
	FixedCost {
		prompt_tokens: estimate_system_prompt_cost().tokens,
		tool_count: schemas.total_active_count,
		schema_tokens: schemas.total_schema_tokens,
	}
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

#[cfg(test)]
mod tests {
	use super::*;

	/// The schemas of the offered tools are in the fixed cost, and they are counted for every
	/// tool a Standard root session is offered on the default model.
	#[test]
	fn the_fixed_cost_counts_the_schemas_of_the_offered_tools() {
		let cost = fixed_cost();
		assert!(cost.prompt_tokens > 0, "{cost:?}");
		assert!(cost.schema_tokens > 0, "{cost:?}");
		let offered = root_tools(
			OrchestratorMode::Standard,
			&SwarmConfig::default(),
			&[],
			&ModelSpec::Kimi,
			true,
			true,
		);
		assert_eq!(cost.tool_count, offered.len());
	}
}
