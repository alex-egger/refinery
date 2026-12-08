//! Benchmark timing and statistics, and the run report that prints or serializes them.

use std::{
	collections::BTreeMap,
	path::PathBuf,
	time::{Duration, Instant},
};

use serde_json::{Value, json};

/// One benchmark's numbers, or the note explaining why it was skipped.
pub(super) struct BenchRun {
	name: &'static str,
	work: Vec<(&'static str, u64)>,
	iterations: usize,
	median: Duration,
	p95: Duration,
	note: Option<String>,
}

impl BenchRun {
	/// A benchmark that could not run on this workspace, kept as a one-line note.
	pub(super) fn skipped(name: &'static str, note: String) -> Self {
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

/// The full run: workspace facts, the fixed cost of a root request, and every benchmark row.
pub(super) struct BenchReport {
	pub(super) workspace: PathBuf,
	pub(super) quick: bool,
	pub(super) rust_files: usize,
	pub(super) rust_lines: usize,
	pub(super) system_prompt_tokens: usize,
	/// How many tools a Standard root session is offered on the default model.
	pub(super) root_tool_count: usize,
	/// The tokens of those tools' schemas.
	pub(super) tool_schema_tokens: usize,
	pub(super) runs: Vec<BenchRun>,
}

/// The line under the table: the fixed cost of a root request, counted in both its parts.
fn fixed_line(prompt_tokens: usize, tool_count: usize, schema_tokens: usize) -> String {
	format!(
		"system prompt + tool schemas: {} tokens (fixed, not timed: the prompt {}, {tool_count} tools' schemas {schema_tokens})",
		prompt_tokens + schema_tokens,
		prompt_tokens
	)
}

impl BenchReport {
	pub(super) fn print_table(&self) {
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
			"{}",
			fixed_line(
				self.system_prompt_tokens,
				self.root_tool_count,
				self.tool_schema_tokens
			)
		);
	}

	pub(super) fn to_json_pretty(&self) -> String {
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
			"root_tool_count": self.root_tool_count,
			"tool_schema_tokens": self.tool_schema_tokens,
			"benchmarks": benchmarks,
		});
		serde_json::to_string_pretty(&value).unwrap_or_else(|_| {
			"{\"schema_version\":1,\"error\":\"serialization failed\"}".to_string()
		})
	}
}

/// Time a benchmark: the first call is the warm-up and the calibration sample, then the
/// iteration count is picked so the timed section spends roughly 0.3-1 s in the closure
/// (less with `--quick`), with every iteration timed separately.
pub(super) fn measure<F, T>(mut f: F, quick: bool) -> (T, usize, Vec<Duration>)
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

pub(super) fn finish_run(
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

	/// The row is named for both parts, so it says both: a prompt's text alone was printed here
	/// for a while, under this name.
	#[test]
	fn the_fixed_cost_is_printed_in_both_its_parts() {
		assert_eq!(
			fixed_line(3005, 35, 10030),
			"system prompt + tool schemas: 13035 tokens (fixed, not timed: the prompt 3005, 35 tools' schemas 10030)"
		);
	}
}
