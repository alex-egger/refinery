//! `refinery memory`: the notes, the ledger and the sources, from a shell.
//!
//! It opens the same file a run does, for the workspace it is called from. A note is removed
//! here, and nowhere else by a person: the model can save and change one, never remove one. The
//! citation check reads a report against the sources, with no model in it.

use std::process::ExitCode;

use refinery_base::Result;
use refinery_base::accounting::unpriced_note;
use refinery_base::error::Context as _;
use refinery_memory::{Note, Store, cite::check, counted, memory_file};
use refinery_tools::{watch, workspace::WORKSPACE_ROOT};
use refinery_tui::theme::format_tokens;

/// `refinery memory`: the command's code is the process's.
pub fn run_memory_cli(args: &[String]) -> std::process::ExitCode {
	run(args)
}

const HELP: &str = "refinery memory: the notes kept for later sessions, the ledger and the sources\n  \
	refinery memory stats            notes by kind, and what every run in the file has taken\n  \
	refinery memory search <words>   the notes that match, the best first (10 at most)\n  \
	refinery memory list [N]         the N latest notes, 50 unless named\n  \
	refinery memory forget <id>      remove one note\n  \
	refinery memory sources [N]      the N latest sources kept, 30 unless named\n  \
	refinery memory watch            the watches, and when each is next due\n  \
	refinery memory watch run [name] run one watch, or everything that is due\n  \
	refinery memory check <file>    a report's [S#] citations and quotations, against them\n\n\
	The file is the one a run keeps for this workspace, the current directory.";

/// The most `search` and `list` show. `list` shows them all unless told fewer.
const SHOWN: usize = 50;
/// The most `sources` shows unless told fewer.
const SOURCE_SHOWN: usize = 30;

/// Run the command. The code is the process's.
pub fn run(args: &[String]) -> ExitCode {
	if args
		.first()
		.is_some_and(|arg| matches!(arg.as_str(), "--help" | "-h" | "help"))
	{
		refinery_base::out::print(&format!("{HELP}\n"));
		return ExitCode::SUCCESS;
	}
	let runtime = match tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
	{
		Ok(runtime) => runtime,
		Err(error) => {
			eprintln!("refinery memory: {error}");
			return ExitCode::FAILURE;
		}
	};
	match runtime.block_on(run_on_file(args)) {
		Ok(code) => code,
		Err(error) => {
			eprintln!("refinery memory: {error}");
			ExitCode::FAILURE
		}
	}
}

async fn run_on_file(args: &[String]) -> Result<ExitCode> {
	let host = WORKSPACE_ROOT.to_string_lossy().into_owned();
	let store = Store::open(&memory_file(), &host).await?;
	let action = args.first().map(String::as_str).unwrap_or("");
	match action {
		"stats" => refinery_base::out::print(&stats_text(&store).await),
		"search" if args.len() > 1 => {
			let words = args[1..].join(" ");
			let text = search_text(&store, &words).await;
			if text.is_empty() {
				refinery_base::out::print("no note here has those words\n");
			} else {
				refinery_base::out::print(&text);
			}
		}
		"list" => {
			let limit = args
				.get(1)
				.and_then(|arg| arg.parse::<usize>().ok())
				.filter(|limit| (1..=SHOWN).contains(limit))
				.unwrap_or(SHOWN);
			refinery_base::out::print(&list_text(&store, limit).await);
		}
		"sources" => {
			let limit = args
				.get(1)
				.and_then(|arg| arg.parse::<usize>().ok())
				.filter(|limit| (1..=SHOWN).contains(limit))
				.unwrap_or(SOURCE_SHOWN);
			let text = sources_text(&store, limit).await;
			if text.is_empty() {
				refinery_base::out::print("no source is kept yet\n");
			} else {
				refinery_base::out::print(&text);
			}
		}
		"watch" => match args.get(1).map(String::as_str) {
			Some("run") => {
				let text = match args.get(2).map(String::as_str).filter(|n| !n.is_empty()) {
					Some(name) => watch::run_named_text(&store, name)
						.await
						.unwrap_or_else(|error| error.to_string()),
					None => watch::run_due_text(&store).await,
				};
				refinery_base::out::print(&text);
			}
			Some(_) => {
				eprintln!("{HELP}");
				return Ok(ExitCode::FAILURE);
			}
			None => {
				let said = watch::list_text(&store, watch::unix_now()).await;
				refinery_base::out::print(&said.unwrap_or_else(|error| error.to_string()));
			}
		},
		"check" if args.len() == 2 => {
			let text = std::fs::read_to_string(&args[1])
				.context(format!("cannot read '{}'", args[1]))?;
			let found = check(&store, &text).await;
			let mut said = String::new();
			for line in found.lines() {
				said.push_str(&line);
				said.push('\n');
			}
			refinery_base::out::print(&said);
			// The code says whether the report holds, for a script.
			if !found.is_clean() {
				return Ok(ExitCode::FAILURE);
			}
		}
		"forget" if args.len() == 2 => {
			let id = args[1]
				.trim_start_matches('#')
				.parse::<i64>()
				.explained(|_| format!("`{}` is not a note's number", args[1]))?;
			if !store.forget(id).await.kept()? {
				eprintln!("refinery memory: there is no note #{id} here");
				return Ok(ExitCode::FAILURE);
			}
			refinery_base::out::print(&format!("forgot #{id}\n"));
		}
		_ => {
			eprintln!("{HELP}");
			return Ok(ExitCode::FAILURE);
		}
	}
	Ok(ExitCode::SUCCESS)
}

/// The notes by kind, then every run's total, then each model's.
pub(crate) async fn stats_text(store: &Store) -> String {
	let mut out = format!("file: {}\nworkspace: {}\n", store.path(), store.workspace);
	let kinds = store.by_kind().await.unwrap_or_default();
	let total: i64 = kinds.iter().map(|kind| kind.count).sum();
	let listed = kinds
		.iter()
		.map(|kind| format!("  {:<12} {}", kind.kind.name(), kind.count))
		.collect::<Vec<_>>()
		.join("\n");
	out.push_str(&format!(
		"notes for this workspace and everywhere: {}\n{listed}\n",
		counted(total, "note")
	));
	if let Ok(all) = store.lifetime().await {
		out.push_str(&format!(
			"every run in this file: {} with model calls · {} · {} in · {} out · ${:.4}{}\n  \
			{}, {} refused\n",
			counted(all.sessions, "session"),
			counted(all.calls, "call"),
			format_tokens(all.input.max(0) as u64),
			format_tokens(all.output.max(0) as u64),
			all.cost,
			unpriced_note(all.unpriced.max(0) as u64),
			counted(all.tools.max(0), "tool call"),
			all.denied
		));
	}
	let models = store.by_model().await.unwrap_or_default();
	if !models.is_empty() {
		out.push_str("by model:\n");
		for model in models {
			out.push_str(&format!(
				"  {:<28} {:>8}   ${:.4}{}\n",
				model.model,
				counted(model.calls, "call"),
				model.cost,
				unpriced_note(model.unpriced.max(0) as u64)
			));
		}
	}
	out
}

/// The notes that match `words`, the best first.
pub(crate) async fn search_text(store: &Store, words: &str) -> String {
	let notes = store.search(words, None, 10).await.unwrap_or_default();
	lines(&notes)
}

/// The sources kept, newest first: each with where it came from, when, and its units.
pub(crate) async fn sources_text(store: &Store, limit: usize) -> String {
	let sources = store.recent_sources(limit).await.unwrap_or_default();
	if sources.is_empty() {
		return String::new();
	}
	let mut out = format!(
		"{} kept, {} shown\n",
		counted(store.count().await.unwrap_or(0), "source"),
		sources.len()
	);
	for source in &sources {
		out.push_str(&format!(
			" {} · {}\n",
			source.line(),
			counted(source.units, "unit")
		));
	}
	out
}

/// The latest notes, newest first.
pub(crate) async fn list_text(store: &Store, limit: usize) -> String {
	let notes = store.recent(limit).await.unwrap_or_default();
	lines(&notes)
}

fn lines(notes: &[Note]) -> String {
	let mut out = String::new();
	for note in notes {
		out.push_str(&note.line());
		out.push('\n');
	}
	out
}

#[cfg(test)]
mod tests;
