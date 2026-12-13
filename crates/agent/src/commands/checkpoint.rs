//! `/undo` and `/checkpoint`: workspace snapshots taken and restored through git.

use ratatui::text::Line;

use super::{CommandCtx, SlashOutcome};
use refinery_base::Result;
use refinery_tui::cards::{accent, body, muted};

/// `/undo`: restore the checkpoint the run took, named or the most recent one.
pub(super) fn handle_undo_command(
	ctx: &mut CommandCtx<'_>,
	arg: &str,
) -> Result<SlashOutcome> {
	let target = if arg.trim().is_empty() {
		None
	} else {
		Some(arg.trim())
	};
	match refinery_tools::checkpoint::CHECKPOINT_MGR.restore(target) {
		Ok((name, reverted)) => {
			let summary = if reverted.is_empty() {
				format!("restored '{name}' (workspace files were already identical)")
			} else {
				format!(
					"restored '{name}' — reverted {} file(s):\n{}",
					reverted.len(),
					reverted.join("\n")
				)
			};
			ctx.tui
				.commit_system_note("workspace undo ✓", vec![Line::from(body(summary))])?;
		}
		Err(e) => {
			ctx.tui.commit_error(&format!("undo failed: {e}"))?;
		}
	}
	Ok(SlashOutcome::Continue)
}

/// `/checkpoint`: save, restore, diff, or list the workspace snapshots.
pub(super) fn handle_checkpoint_command(
	ctx: &mut CommandCtx<'_>,
	arg: &str,
) -> Result<SlashOutcome> {
	let sub = if arg.trim().is_empty() {
		"list"
	} else {
		arg.trim()
	};
	let (sub_cmd, sub_arg) = sub
		.split_once(' ')
		.map(|(a, b)| (a.trim(), Some(b.trim())))
		.unwrap_or((sub, None));
	match sub_cmd {
		"save" => save(ctx, sub_arg)?,
		"restore" => restore(ctx, sub_arg)?,
		"diff" => diff(ctx, sub_arg)?,
		_ => list(ctx)?,
	}
	Ok(SlashOutcome::Continue)
}

/// Capture the workspace under a name, or the next free one.
fn save(ctx: &mut CommandCtx<'_>, name: Option<&str>) -> Result<()> {
	match refinery_tools::checkpoint::CHECKPOINT_MGR.save(name, None, None) {
		Ok(cp) => {
			ctx.tui.commit_system_note(
				"checkpoint saved ✓",
				vec![Line::from(body(format!(
					"saved '{}' ({} files captured)",
					cp.name,
					cp.files.len()
				)))],
			)?;
		}
		Err(e) => ctx
			.tui
			.commit_error(&format!("checkpoint save failed: {e}"))?,
	}
	Ok(())
}

/// Put the workspace back to a checkpoint.
fn restore(ctx: &mut CommandCtx<'_>, name: Option<&str>) -> Result<()> {
	match refinery_tools::checkpoint::CHECKPOINT_MGR.restore(name) {
		Ok((name, reverted)) => {
			ctx.tui.commit_system_note(
				"checkpoint restored ✓",
				vec![Line::from(body(format!(
					"restored '{name}' (reverted {} files)",
					reverted.len()
				)))],
			)?;
		}
		Err(e) => ctx
			.tui
			.commit_error(&format!("checkpoint restore failed: {e}"))?,
	}
	Ok(())
}

/// What changed in the workspace since a checkpoint.
fn diff(ctx: &mut CommandCtx<'_>, name: Option<&str>) -> Result<()> {
	match refinery_tools::checkpoint::CHECKPOINT_MGR.diff(name) {
		Ok(diffs) => {
			let text = if diffs.is_empty() {
				"0 modifications relative to checkpoint ✓".to_string()
			} else {
				format!("{} modified file(s):\n{}", diffs.len(), diffs.join("\n"))
			};
			ctx.tui
				.commit_system_note("checkpoint diff", vec![Line::from(body(text))])?;
		}
		Err(e) => ctx
			.tui
			.commit_error(&format!("checkpoint diff failed: {e}"))?,
	}
	Ok(())
}

/// Every checkpoint saved so far, with how many files each one holds.
fn list(ctx: &mut CommandCtx<'_>) -> Result<()> {
	let saved = refinery_tools::checkpoint::CHECKPOINT_MGR.list();
	let lines: Vec<Line> = if saved.is_empty() {
		vec![Line::from(muted("0 saved checkpoints"))]
	} else {
		saved
			.iter()
			.map(|(name, count, note)| {
				let note_s = note
					.as_deref()
					.map(|n| format!(" — {n}"))
					.unwrap_or_default();
				Line::from(vec![
					accent("• "),
					body(name.clone()),
					muted(format!(" ({count} files){note_s}")),
				])
			})
			.collect()
	};
	ctx.tui.commit_system_note("workspace checkpoints", lines)?;
	Ok(())
}
