//! `/game`: the verbs over the game this tab is playing — hand its tables to the white cell,
//! end it where it stands, see the moves so far, and export the log once it has ended, as
//! Markdown or, to a `.json` file, as the same log structured.

use ratatui::text::Line;

use refinery_base::Result;
use refinery_legacy_matrix_wargame::{
	engine::{GameEvent, Spend},
	log,
	tabs::{self, NoticeKind, TabNotice},
};
use refinery_memory::{GameRow, Opened, open, take_notice};
use refinery_tools::workspace::{resolve_workspace_write_path, workspace_root};
use refinery_tui::cards::{body, dim, muted, warn};
use refinery_tui::{FrontEnd, SessionId};

/// `/game auto` hands every table from here on to the white cell; `/game end` finishes the game
/// where it stands; `/game log` shows the moves, or names the log once it has ended; `/game
/// export <file>` writes the rendered log to a path in the workspace. A bare `/game` says this.
pub(super) async fn handle_game_command(tui: &mut dyn FrontEnd, arg: &str) -> Result<()> {
	let tab = tui.workbench().active_id();
	if tabs::with_game(tab, |_| ()).is_none() {
		return tui
			.commit_error("no game runs in this tab: start one with `/wargame <scenario>`");
	}
	let (verb, rest) = match arg.split_once(char::is_whitespace) {
		Some((verb, rest)) => (verb, rest.trim()),
		None => (arg.trim(), ""),
	};
	match verb {
		"auto" => {
			tabs::with_game(tab, |game| game.auto = true);
			if tabs::spawn_auto(tab) {
				tui.commit_system_note(
					"game",
					vec![Line::from(body(
						"the white cell takes the table in hand: it rules every move still \
						 waiting, and the table comes back with its words",
					))],
				)
			} else {
				tui.commit_system_note(
					"game",
					vec![Line::from(body(
						"from here on a white-cell leaf rules every table; it takes the next \
						 one when the sides have moved",
					))],
				)
			}
		}
		"end" => end(tui, tab).await,
		"log" => log_(tui, tab).await,
		"export" => export(tui, tab, rest).await,
		_ => usage(tui),
	}
}

/// What the game's events and the white cell's words draw in the tab they belong to. Called by
/// the loop's game arm, one notice at a time.
pub(crate) fn render_notice(tui: &mut dyn FrontEnd, notice: TabNotice) -> Result<()> {
	let TabNotice { session, kind } = notice;
	tui.set_output_session(session);
	match kind {
		NoticeKind::AutoOff(reason) => tui.commit_system_note(
			"game",
			vec![
				Line::from(warn(reason)),
				Line::from(dim(
					"the table is yours again: rule it with `<n> ok|part|fail - reason`",
				)),
			],
		)?,
		NoticeKind::Event(event) => match event {
			GameEvent::Started {
				title,
				sides,
				turns,
				..
			} => {
				tui.commit_system_note(
					"wargame",
					refinery_legacy_matrix_wargame::transcript::started_lines(
						&title, &sides, turns,
					),
				)?;
			}
			GameEvent::MovesTable { turn, moves, notes } => {
				tui.commit_system_note(
					&format!("wargame · turn {turn}"),
					refinery_legacy_matrix_wargame::transcript::moves_lines(
						turn, &moves, &notes,
					),
				)?;
			}
			GameEvent::AwaitingRuling {
				turn,
				moves,
				unruled,
			} => {
				let mut lines =
					refinery_legacy_matrix_wargame::transcript::moves_lines(turn, &moves, &[]);
				lines.push(refinery_legacy_matrix_wargame::transcript::ruling_ask(
					&unruled,
				));
				tui.commit_system_note(
					&format!("wargame · turn {turn} · awaiting your ruling"),
					lines,
				)?;
				// A tab that handed its tables to the white cell has it take this one now.
				tabs::spawn_auto(session);
			}
			GameEvent::RulingTaken {
				turn,
				move_id,
				word,
				reason,
				left,
			} => {
				tui.commit_system_note(
					&format!("wargame · turn {turn}"),
					vec![
						refinery_legacy_matrix_wargame::transcript::ruling_taken_line(
							move_id, word, &reason, left,
						),
					],
				)?;
			}
			GameEvent::Ruled { turn, moves } => {
				tui.commit_system_note(
					&format!("wargame · turn {turn} · ruled"),
					refinery_legacy_matrix_wargame::transcript::moves_lines(turn, &moves, &[]),
				)?;
			}
			GameEvent::Finished {
				reason,
				note,
				turns_played,
				cost_usd,
				tokens_used,
				cached_tokens,
				written_to,
				watches,
			} => {
				tui.commit_system_note(
					"wargame",
					refinery_legacy_matrix_wargame::transcript::finished_lines(
						&reason,
						&note,
						turns_played,
						Spend {
							cost_usd,
							tokens: tokens_used,
							cached_tokens,
						},
						written_to.as_deref(),
						watches,
					),
				)?;
			}
		},
	}
	Ok(())
}

/// `/game end`: the game finishes where it stands. The sides' runs in flight are cancelled, the
/// log is written with the moves there are, and no after-action runs — the line says all three.
async fn end(tui: &mut dyn FrontEnd, tab: SessionId) -> Result<()> {
	let Some(ended) = tabs::end(tab) else {
		return tui.commit_error("no game runs in this tab");
	};
	let Some(game_id) = ended.game_id else {
		return tui.commit_system_note(
			"game",
			vec![Line::from(body(
				"the game is ended where it stands; nothing was written: its row never \
			           reached the memory file",
			))],
		);
	};
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return tui.commit_error(&reason);
		}
	};
	store
		.finish_game(game_id, "ended by `/game end`", ended.spent)
		.await
		.map_err(|error| {
			refinery_base::Error::from(format!("the game's row could not be closed ({error})"))
		})?;
	let turns = store
		.game_moves(game_id)
		.await
		.map(|moves| moves.iter().map(|play| play.turn).max().unwrap_or(0))
		.unwrap_or(0);
	let mut lines = vec![Line::from(body(format!(
		"the game is ended where it stands · {turns} turn{} played · ${:.4} of its runs · \
			 the sides' runs in flight were cancelled · no after-action runs",
		if turns == 1 { "" } else { "s" },
		ended.spent
	)))];
	if let Ok(Some(row)) = store.game_by_id(game_id).await
		&& let Ok(path) = log::write_game_file(&store, &row, workspace_root().as_path()).await
	{
		lines.push(Line::from(muted(format!(
			"the log is written with the moves there are: {}",
			path.display()
		))));
	}
	tui.commit_system_note("game", lines)
}

/// `/game log`: while the game runs, the moves so far, a table a turn; once it has ended, the
/// file its log is in.
async fn log_(tui: &mut dyn FrontEnd, tab: SessionId) -> Result<()> {
	let Some((game_id, running)) = tabs::with_game(tab, |game| (game.game_id, game.running))
	else {
		return tui.commit_error("no game runs in this tab");
	};
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return tui.commit_error(&reason);
		}
	};
	let Some(game_id) = game_id else {
		return tui.commit_error(
			"the game's row is not in the memory file, so there is nothing \
		                          to show yet",
		);
	};
	if running {
		let moves = store.game_moves(game_id).await.unwrap_or_default();
		let mut lines = Vec::new();
		let mut turn = 0;
		for play in &moves {
			if play.turn != turn {
				turn = play.turn;
				let same_turn: Vec<_> = moves
					.iter()
					.filter(|move_| move_.turn == turn)
					.cloned()
					.collect();
				lines.extend(refinery_legacy_matrix_wargame::transcript::moves_lines(
					turn as usize,
					&same_turn,
					&[],
				));
			}
		}
		if lines.is_empty() {
			lines.push(Line::from(body(
				"no move has been made yet: the sides open the first turn",
			)));
		}
		return tui.commit_system_note("wargame · moves so far", lines);
	}
	let row = store.game_by_id(game_id).await.ok().flatten();
	let Some(row) = row else {
		return tui.commit_error("there is no game's row in the memory file to log");
	};
	tui.commit_system_note(
		"game",
		vec![Line::from(body(format!(
			"the log of \"{}\" is in {}",
			row.title,
			log::markdown_path(workspace_root().as_path(), &row).display()
		)))],
	)
}

/// `/game export <file>`: the rendered log of an ended game, written to a path in the workspace.
async fn export(tui: &mut dyn FrontEnd, tab: SessionId, file: &str) -> Result<()> {
	if file.is_empty() {
		return tui.commit_error(
			"usage: /game export <file> — the log of the ended game, \
		                          written to a path in the workspace",
		);
	}
	let Some((game_id, running)) = tabs::with_game(tab, |game| (game.game_id, game.running))
	else {
		return tui.commit_error("no game runs in this tab");
	};
	if running {
		return tui.commit_error(
			"the game is still playing: `/game log` shows the moves, and the export comes \
			 after it has ended",
		);
	}
	let store = match open().await {
		Opened::Ready(store) => store,
		Opened::Off(reason) => {
			let _ = take_notice();
			return tui.commit_error(&reason);
		}
	};
	let Some(game_id) = game_id else {
		return tui.commit_error(
			"the game's row is not in the memory file, so there is nothing \
		                          to export",
		);
	};
	let row: Option<GameRow> = store.game_by_id(game_id).await.ok().flatten();
	let Some(row) = row else {
		return tui.commit_error("there is no game's row in the memory file to export");
	};
	// A file the user named that cannot be resolved or written is a card, not a crash: an `Err`
	// out of a slash command is fatal to the terminal.
	let path = match resolve_workspace_write_path(file) {
		Ok(path) => path,
		Err(error) => {
			return tui.commit_error(&format!(
				"`{file}` is not a file this workspace holds ({error})"
			));
		}
	};
	if let Err(error) = log::export_game_file(&store, &row, &path).await {
		return tui.commit_error(&format!("cannot write '{}': {error}", path.display()));
	}
	tui.commit_system_note(
		"game",
		vec![Line::from(body(format!(
			"wrote {} (game #{}, {})",
			path.display(),
			row.id,
			row.title
		)))],
	)
}

/// The usage card: what `/game` takes.
fn usage(tui: &mut dyn FrontEnd) -> Result<()> {
	tui.commit_system_note(
		"game",
		vec![
			Line::from(muted(
				"`/game auto` — from here on a white-cell leaf rules every table",
			)),
			Line::from(muted(
				"`/game end` — the game finishes where it stands; the log keeps the moves",
			)),
			Line::from(muted(
				"`/game log` — the moves so far, or the log's file once it has ended",
			)),
			Line::from(muted(
				"`/game export <file>` — the rendered log, written to a workspace path; a \
			 `.json` file gets the JSON",
			)),
		],
	)
}
