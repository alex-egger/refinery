//! The benchmark bodies: one function per timed hot path, plus their synthetic fixtures.

use std::hint::black_box;

use rig::{
	message::{Message, ProviderCallId, ToolName, ToolResult, ToolResultContent, UserContent},
	tool::{Tool, ToolContext},
};
use serde_json::json;
use tokio::runtime::Runtime;

use refinery_agent::context_estimate::estimate_context_accounting;
use refinery_base::ModelSpec;
use refinery_catalog::ToolRegistry;
use refinery_compaction::{PruneOptions, prune_messages_with_options};
use refinery_memory::{
	AchEvidence, AchHypothesis, AchMatrix, AchRating, Kind, NewSource, Origin, RecallArgs,
	Scope, SourceSearchArgs, Store, Unit, recall_in, source_search_in,
};
use refinery_swarm::convoy::{ConvoyTaskSpec, validate_convoy_specs};
use refinery_tools::{
	ach::{diagnostics, layout},
	diff::{DiffStatus, FileDiff, build_hunks, compute_line_diff},
	fs_read::{ReadFile, ReadFileArgs},
	grep::grep_compact,
	ioc::extract,
	outline::{FileOutline, FileOutlineArgs},
	workspace::line_hash,
};
use refinery_tui::render::{markdown_to_owned_lines, wrap_lines_to_rows};

use super::report::{BenchRun, finish_run, measure};

/// Width the transcript renderer wraps the fixture document into.
const BENCH_RENDER_WIDTH: u16 = 110;

/// One `recall` over a thousand notes. Two hold every word of the search and four hundred hold
/// two of them, so what it returns is ranked twice: by every word, then by pairs.
pub(super) fn bench_recall(rt: &Runtime, quick: bool) -> Result<BenchRun, String> {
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

/// One `source_search` over a thousand stored pages. Each is one unit of a sentence; eight hold
/// every word of the search and three hundred hold one or two, so the best have to be ranked.
pub(super) fn bench_source_search(rt: &Runtime, quick: bool) -> Result<BenchRun, String> {
	let dir =
		std::env::temp_dir().join(format!("refinery-bench-sources-{}", std::process::id()));
	let _ = std::fs::remove_dir_all(&dir);
	let filled = rt.block_on(async {
		let store = Store::open(&dir.join("memory.db"), "/bench")
			.await
			.map_err(|error| format!("memory file: {error}"))?;
		for index in 0..1_000_u32 {
			let text = match index {
				500..=507 => {
					format!(
						"The radar acquisition range is given as {index} km in the manual."
					)
				}
				index if index % 5 == 0 => {
					format!("the acquisition range of radar set {index}")
				}
				index if index % 5 == 1 => {
					format!("a radar log for site {index}, acquisition pending")
				}
				_ => format!("release {index} notes are in the docs"),
			};
			let url = format!("https://bench.test/page-{index}");
			store
				.put(&NewSource {
					url: &url,
					final_url: &url,
					origin: Origin::Web,
					published_at: "",
					path: "",
					title: &format!("Page {index}"),
					content_type: "text/html",
					sha256: "0000".to_string(),
					status: 200,
					bytes: 100,
					units: vec![Unit {
						label: "block 1".to_string(),
						text,
					}],
				})
				.await
				.map_err(|error| format!("a page: {error}"))?;
		}
		Ok::<_, String>(store)
	});
	let store = filled?;
	let args = SourceSearchArgs {
		query: "radar acquisition range".to_string(),
		limit: Some(8),
	};
	let (found, iterations, samples) = measure(
		|| {
			black_box(
				rt.block_on(source_search_in(&args, &store))
					.map(|out| out.matches(" · unit ").count() as u64),
			)
		},
		quick,
	);
	// The file is shut with the store, so the scratch directory can go.
	drop(store);
	let _ = std::fs::remove_dir_all(&dir);
	Ok(finish_run(
		"source_search",
		vec![("pages", 1_000), ("found", found.unwrap_or(0))],
		iterations,
		samples,
	))
}

/// `ioc_extract` over 200 KB of text in which every kind of indicator is scattered: addresses
/// from the blocks kept for documentation, hosts under `.test`, URLs, three kinds of hash and
/// CVE identifiers, so each pattern meets what it is for.
pub(super) fn bench_ioc_extract(quick: bool) -> Result<BenchRun, String> {
	let text = indicator_text();
	let bytes = text.len() as u64;
	let (found, iterations, samples) =
		measure(|| black_box(extract(&text)).count() as u64, quick);
	Ok(finish_run(
		"ioc_extract",
		vec![("bytes", bytes), ("indicators", found)],
		iterations,
		samples,
	))
}

/// The text `ioc_extract` reads: one report a line until it passes 200 KB, each with an
/// address, a host, a URL carrying a hash, a sample of each hash kind and a CVE identifier.
fn indicator_text() -> String {
	let mut text = String::new();
	let mut report = 0_u32;
	while text.len() < 200_000 {
		let address = format!("198.51.100.{}", report % 250);
		text.push_str(&format!(
			"Report {report}: the beacon at {address} resolved from host-{report}.relay.test and \
			 fetched https://mirror-{report}.relay.test/pkg/{}/setup; the sample's md5 is {}, its \
			 sha1 is {} and its sha256 is {}. It is filed under CVE-2026-{}.\n",
			hex_of(report as u64 + 1, 64),
			hex_of(report as u64 + 11, 32),
			hex_of(report as u64 + 101, 40),
			hex_of(report as u64 + 1_001, 64),
			10_000 + report % 80_000,
		));
		report += 1;
	}
	text
}

/// A run of hexadecimal digits of the given width, different for every seed: what a hash looks
/// like to the patterns, and to nothing else.
fn hex_of(seed: u64, width: usize) -> String {
	let mut out = String::with_capacity(width + 16);
	// Odd, so the multiplier never folds it to zero, and different for every seed.
	let mut state = seed.wrapping_mul(2).wrapping_add(1);
	while out.len() < width {
		out.push_str(&format!("{state:016x}"));
		state = state
			.wrapping_mul(6_364_136_223_846_793_005)
			.wrapping_add(1_442_695_040_888_963_407);
	}
	out.truncate(width);
	out
}

/// An ACH matrix of twenty rows of evidence against six hypotheses, every cell rated: laid out
/// as the panel draws it and read for the rows and the cells that would change the leader.
pub(super) fn bench_ach(quick: bool) -> Result<BenchRun, String> {
	let matrix = ach_matrix();
	let cells = matrix.cells();
	let (lines, iterations, samples) = measure(
		|| {
			black_box(layout(&matrix));
			diagnostics(&matrix, &cells).len() as u64
		},
		quick,
	);
	Ok(finish_run(
		"ach",
		vec![("rows", 20), ("columns", 6), ("lines", lines)],
		iterations,
		samples,
	))
}

/// A matrix of twenty rows and six columns with every cell rated, on a pattern that gives the
/// columns different totals.
fn ach_matrix() -> AchMatrix {
	let hypotheses = (1..=6)
		.map(|number| AchHypothesis {
			number,
			text: format!("Reading {number} of the report holds"),
		})
		.collect();
	let evidence = (1..=20)
		.map(|number| AchEvidence {
			number,
			text: format!("Finding {number} of the kept report"),
			source_id: 12,
			source_title: Some("The kept report".to_string()),
		})
		.collect();
	let ratings = (1..=20)
		.flat_map(|row| (1..=6).map(move |column| (row, column)))
		.map(|(row, column)| AchRating {
			evidence: row,
			hypothesis: column,
			score: (row * 7 + column * 3) % 5 - 2,
			note: String::new(),
			by: "model".to_string(),
		})
		.collect();
	AchMatrix {
		id: 1,
		question: "Which reading of the report holds?".to_string(),
		opened_at: String::new(),
		hypotheses,
		evidence,
		ratings,
	}
}

/// Building the native-only registry: no MCP servers, no child process, thirty-seven tool mounts.
pub(super) fn bench_mount(quick: bool) -> Result<BenchRun, String> {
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
pub(super) fn bench_grep(quick: bool) -> Result<BenchRun, String> {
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
pub(super) fn bench_read_file(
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
pub(super) fn bench_file_outline(
	rt: &Runtime,
	rel: &str,
	quick: bool,
) -> Result<BenchRun, String> {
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

/// Line diff between as much of the largest file as BENCH_DIFF_LINES takes and a copy of it
/// with every 25th line changed and every 100th deleted, then hunk building and unified
/// rendering.
pub(super) fn bench_diff(
	old_lines: &[&str],
	rel: &str,
	quick: bool,
) -> Result<BenchRun, String> {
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
pub(super) fn bench_anchors(lines: &[&str], quick: bool) -> Result<BenchRun, String> {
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
pub(super) fn bench_prune(history: &[Message], quick: bool) -> Result<BenchRun, String> {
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
pub(super) fn bench_convoy(quick: bool) -> Result<BenchRun, String> {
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
			touch_paths: vec![
				format!("crates/task{index}/src"),
				format!("crates/task{index}/tests"),
			],
			..Default::default()
		})
		.collect()
}

/// Markdown-to-lines flattening plus row wrapping of a ~200-line fixture document.
pub(super) fn bench_render(quick: bool) -> Result<BenchRun, String> {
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
			"- first item mentioning `src/bench.rs`\n- second item long enough to wrap across the row budget on a narrow terminal\n",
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
pub(super) fn bench_tokens(history: &[Message], quick: bool) -> Result<BenchRun, String> {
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
pub(super) fn synthetic_history() -> Vec<Message> {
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
				call: match ProviderCallId::new(format!("call_{index}")) {
					Some(id) => id.into(),
					None => refinery_base::invariant(&format!(
						"the benchmark's own call id `call_{index}` was refused"
					)),
				},
				name: match ToolName::new("read_file") {
					Ok(name) => name,
					Err(error) => refinery_base::invariant(&format!(
						"the benchmark's own tool name was refused: {error:?}"
					)),
				},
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
