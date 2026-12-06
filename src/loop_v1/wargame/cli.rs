//! `refinery wargame`: the games in the memory file, from a shell.
//!
//! It opens the same file a run does, for the workspace it is called from. `list` names the
//! games, `show` prints one as the Markdown log it is, and `export` writes that log to a file.
//! Starting a game is the TUI's; a game a shell can see has already been played.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;

use crate::{
	Result,
	loop_v1::{
		memory::{GameRow, Store, memory_file},
		tools::workspace::WORKSPACE_ROOT,
		wargame::log,
	},
};

const HELP: &str = "refinery wargame: the games that have been played\n  \
	refinery wargame list                the games in the file, latest first\n  \
	refinery wargame show <id|slug>      one game's log, as Markdown\n  \
	refinery wargame export <id|slug> <file>   the same log, written to a file\n\n\
	The file is the one a run keeps for this workspace, the current directory.";

/// The most `list` shows.
const SHOWN: usize = 20;

/// Run the command. The code is the process's.
pub fn run(args: &[String]) -> ExitCode {
	if args
		.first()
		.is_some_and(|arg| matches!(arg.as_str(), "--help" | "-h" | "help"))
	{
		println!("{HELP}");
		return ExitCode::SUCCESS;
	}
	let action = args.first().map(String::as_str).unwrap_or("");
	// The arguments are checked before the file is opened, so a mistyped command costs nothing.
	match action {
		"list" => {}
		"show" if args.len() == 2 => {}
		"export" if args.len() == 3 => {}
		_ => {
			eprintln!("{HELP}");
			return ExitCode::FAILURE;
		}
	}
	let runtime = match tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
	{
		Ok(runtime) => runtime,
		Err(error) => {
			eprintln!("refinery wargame: {error}");
			return ExitCode::FAILURE;
		}
	};
	match runtime.block_on(run_on_file(args)) {
		Ok(code) => code,
		Err(error) => {
			eprintln!("refinery wargame: {error}");
			ExitCode::FAILURE
		}
	}
}

async fn run_on_file(args: &[String]) -> Result<ExitCode> {
	let host = WORKSPACE_ROOT.to_string_lossy().into_owned();
	let store = Arc::new(Store::open(&memory_file(), &host).await?);
	match args.first().map(String::as_str).unwrap_or("") {
		"list" => {
			let games = store.recent_games(SHOWN).await.unwrap_or_default();
			if games.is_empty() {
				println!("no game is kept yet: one is started from the TUI");
				return Ok(ExitCode::SUCCESS);
			}
			for game in games {
				println!(
					"#{} {} `{}` — {}, {}",
					game.id,
					game.slug,
					game.title,
					if game.finished_at.is_empty() {
						"in play".to_string()
					} else if game.stop_reason.is_empty() {
						"finished".to_string()
					} else {
						game.stop_reason.clone()
					},
					crate::loop_v1::memory::date_of(&game.started_at).unwrap_or(""),
				);
			}
		}
		"show" => {
			let Some(game) = find_game(&store, &args[1]).await? else {
				return Ok(ExitCode::FAILURE);
			};
			print!("{}", log::render_game(&store, &game).await);
		}
		"export" => {
			let Some(game) = find_game(&store, &args[1]).await? else {
				return Ok(ExitCode::FAILURE);
			};
			log::export_game_file(&store, &game, Path::new(&args[2]))
				.await
				.map_err(|error| format!("cannot write '{}': {error}", args[2]))?;
			println!("wrote {} (game #{}, {})", args[2], game.id, game.title,);
		}
		_ => unreachable!("the arguments were checked before the file was opened"),
	}
	Ok(ExitCode::SUCCESS)
}

/// The game a name or a number names: a number is a game's number, a word its slug's latest.
async fn find_game(store: &Arc<Store>, name: &str) -> Result<Option<GameRow>> {
	let found = match name.trim().trim_start_matches('#').parse::<i64>() {
		Ok(id) => store.game_by_id(id).await?,
		Err(_) => store.latest_game_by_slug(name.trim()).await?,
	};
	if found.is_none() {
		eprintln!("refinery wargame: there is no game `{name}` in this workspace's file");
	}
	Ok(found)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The words the command takes are checked before the memory file is opened, so a mistyped
	/// command in a test never touches one.
	#[test]
	fn the_arguments_are_checked_before_any_file_is_opened() {
		for args in [
			vec![],
			vec!["show".to_string()],
			vec!["show".to_string(), "1".to_string(), "extra".to_string()],
			vec!["export".to_string(), "1".to_string()],
			vec!["play".to_string()],
		] {
			assert_eq!(run(&args), ExitCode::FAILURE, "{args:?}");
		}
		assert_eq!(run(&["--help".to_string()]), ExitCode::SUCCESS);
	}
}
