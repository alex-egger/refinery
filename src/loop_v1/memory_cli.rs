//! `refinery memory`: the notes, the ledger and the sources, from a shell.
//!
//! It opens the same file a run does, for the workspace it is called from. A note is removed
//! here, and nowhere else by a person: the model can save and change one, never remove one. The
//! citation check reads a report against the sources, with no model in it.

use std::process::ExitCode;

use crate::{
	Result,
	loop_v1::{
		memory::{Note, Store, cite::check, counted, memory_file},
		tools::{watch, workspace::WORKSPACE_ROOT},
		tui::theme::format_tokens,
	},
};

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
		println!("{HELP}");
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
		"stats" => print!("{}", stats_text(&store).await),
		"search" if args.len() > 1 => {
			let words = args[1..].join(" ");
			let text = search_text(&store, &words).await;
			if text.is_empty() {
				println!("no note here has those words");
			} else {
				print!("{text}");
			}
		}
		"list" => {
			let limit = args
				.get(1)
				.and_then(|arg| arg.parse::<usize>().ok())
				.filter(|limit| (1..=SHOWN).contains(limit))
				.unwrap_or(SHOWN);
			print!("{}", list_text(&store, limit).await);
		}
		"sources" => {
			let limit = args
				.get(1)
				.and_then(|arg| arg.parse::<usize>().ok())
				.filter(|limit| (1..=SHOWN).contains(limit))
				.unwrap_or(SOURCE_SHOWN);
			let text = sources_text(&store, limit).await;
			if text.is_empty() {
				println!("no source is kept yet");
			} else {
				print!("{text}");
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
				print!("{text}");
			}
			Some(_) => {
				eprintln!("{HELP}");
				return Ok(ExitCode::FAILURE);
			}
			None => {
				let said = watch::list_text(&store, watch::unix_now()).await;
				print!("{}", said.unwrap_or_else(|error| error.to_string()));
			}
		},
		"check" if args.len() == 2 => {
			let text = std::fs::read_to_string(&args[1])
				.map_err(|error| format!("cannot read '{}': {error}", args[1]))?;
			let found = check(&store, &text).await;
			for line in found.lines() {
				println!("{line}");
			}
			// The code says whether the report holds, for a script.
			if !found.is_clean() {
				return Ok(ExitCode::FAILURE);
			}
		}
		"forget" if args.len() == 2 => {
			let id = args[1]
				.trim_start_matches('#')
				.parse::<i64>()
				.map_err(|_| format!("`{}` is not a note's number", args[1]))?;
			if !store.forget(id).await? {
				eprintln!("refinery memory: there is no note #{id} here");
				return Ok(ExitCode::FAILURE);
			}
			println!("forgot #{id}");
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
			"every run in this file: {} with model calls · {} · {} in · {} out · ${:.4}\n  \
			{}, {} refused\n",
			counted(all.sessions, "session"),
			counted(all.calls, "call"),
			format_tokens(all.input.max(0) as u64),
			format_tokens(all.output.max(0) as u64),
			all.cost,
			counted(all.tools.max(0), "tool call"),
			all.denied
		));
	}
	let models = store.by_model().await.unwrap_or_default();
	if !models.is_empty() {
		out.push_str("by model:\n");
		for model in models {
			out.push_str(&format!(
				"  {:<28} {:>8}   ${:.4}\n",
				model.model,
				counted(model.calls, "call"),
				model.cost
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
mod tests {
	use sqlx::SqlitePool;

	use super::*;
	use crate::loop_v1::memory::{Kind, NewSource, Origin, Scope, Unit, date_of, now};
	use crate::loop_v1::model::TurnUsageSummary;

	fn app(pool: SqlitePool) -> Store {
		Store::on(pool, "/work/app")
	}

	/// The text with its runs of spaces folded, so a column's width is not part of the test.
	fn flat(text: &str) -> String {
		text.split_whitespace().collect::<Vec<_>>().join(" ")
	}

	#[sqlx::test(migrations = "crates/memory/migrations")]
	async fn stats_count_the_notes_and_the_runs(pool: SqlitePool) {
		let store = app(pool);
		let empty = stats_text(&store).await;
		assert!(
			empty.contains("notes for this workspace and everywhere: 0 notes\n\n"),
			"{empty}"
		);
		assert!(
			empty.contains("every run in this file: 0 sessions with model calls"),
			"{empty}"
		);
		assert!(!empty.contains("by model:"), "{empty}");

		for (kind, text) in [(Kind::Fact, "first"), (Kind::Decision, "second")] {
			store
				.remember(Scope::Workspace, kind, text, "test")
				.await
				.unwrap();
		}
		let session = store.session(Some(1)).await.unwrap();
		store
			.model_request(
				session,
				"root",
				"z-ai/glm-5.3",
				&TurnUsageSummary {
					input_tokens: Some(2_000),
					output_tokens: Some(400),
					turn_cost: Some(0.0123),
					..Default::default()
				},
				std::time::Duration::ZERO,
			)
			.await
			.unwrap();
		let text = flat(&stats_text(&store).await);
		assert!(text.contains("file: "), "{text}");
		assert!(
			text.contains(
				"workspace: /work/app notes for this workspace and everywhere: 2 notes"
			),
			"{text}"
		);
		assert!(
			text.contains("2 notes decision 1 fact 1 every run"),
			"{text}"
		);
		assert!(
			text.contains(
				"1 session with model calls · 1 call · 2,000 in · 400 out · $0.0123"
			),
			"{text}"
		);
		assert!(
			text.contains("0 tool calls, 0 refused by model: z-ai/glm-5.3 1 call $0.0123"),
			"{text}"
		);
	}

	#[sqlx::test(migrations = "crates/memory/migrations")]
	async fn sources_are_listed_with_their_units_and_nothing_else(pool: SqlitePool) {
		let store = app(pool);
		assert_eq!(sources_text(&store, 5).await, "");
		store
			.put(&NewSource {
				url: "https://a.test/isr",
				final_url: "https://a.test/isr",
				origin: Origin::Web,
				published_at: "",
				path: "",
				title: "Collection plans",
				content_type: "text/html",
				sha256: "0000".to_string(),
				status: 200,
				bytes: 100,
				units: vec![
					Unit {
						label: "block 1".to_string(),
						text: "One.".to_string(),
					},
					Unit {
						label: "block 2".to_string(),
						text: "Two.".to_string(),
					},
				],
			})
			.await
			.unwrap();
		let today = date_of(&now()).unwrap().to_string();
		assert_eq!(
			sources_text(&store, 5).await,
			format!(
				"1 source kept, 1 shown\n [S1] Collection plans · https://a.test/isr · web · fetched {today} · 2 units\n"
			)
		);
	}

	#[sqlx::test(migrations = "crates/memory/migrations")]
	async fn search_and_list_show_a_note_per_line(pool: SqlitePool) {
		let store = app(pool);
		assert_eq!(search_text(&store, "ledger").await, "");
		assert_eq!(list_text(&store, 5).await, "");
		store
			.remember(
				Scope::Global,
				Kind::HowTo,
				"the ledger is flushed nightly",
				"runbook",
			)
			.await
			.unwrap();
		store
			.remember(
				Scope::Global,
				Kind::Fact,
				"the cache is redis",
				"redis.conf",
			)
			.await
			.unwrap();
		let found = search_text(&store, "flushed").await;
		assert_eq!(found.lines().count(), 1, "{found}");
		assert!(
			found.starts_with("#1 [how_to · global] the ledger is flushed nightly (runbook, "),
			"{found}"
		);
		let listed = list_text(&store, 1).await;
		assert!(
			listed.starts_with("#2 [fact · global] the cache is redis"),
			"{listed}"
		);
	}
}
