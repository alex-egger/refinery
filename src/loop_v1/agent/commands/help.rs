//! Help text for `/help` and its aliases.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::{
	Result,
	loop_v1::tui::{
		InlineTui,
		theme::{ACCENT_WARN, BRAND_CYAN, BRAND_VIOLET, TEXT_BODY, TEXT_MUTED},
	},
};

pub(super) fn commit_help(tui: &mut InlineTui) -> Result<()> {
	tui.commit_system_note(
		"commands & vim ergonomics",
		vec![
			Line::from(vec![
				Span::styled("/v [verbose|full|compact]", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — cycle or set reasoning/tool verbosity (`:v`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/m | /model [kimi|glm|cheap|<id>]", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — view or switch active model (`:model`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/status                  ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — compare build/current Git and source provenance; show restart need",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/tools                   ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — list active native & MCP tools (`:tools`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/skills                 ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — the skills installed, and which are loaded",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/memory [forget <id>]   ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — the notes kept for later sessions; remove one",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/sources [check <file>]  ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — what the tools fetched and kept; check a report's citations",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/ach [rate m e h score]  ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — the competing-hypotheses matrix, its totals, and your override of a rating",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/watch [run [name]]   ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — the watches and when each is next due; run one, or everything due",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/dossier [export|remove]", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — the entities a source states and their links; export them; remove one",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/wargame <scenario>    ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — start a game in this tab, with you as its referee",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/game [auto|end|log|export]", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — the game in this tab: hand rulings to a white cell, end it, its log",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/redteam <file|text>     ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — four stances argue against your document; the ranked report lands when done",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/decide <question>      ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — a decision weighed in the background; the ranking lands in decisions/",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/audit [layer…]          ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — the host audit, as a background job on the blue_team specialist",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/usage                   ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — what this run's model calls took, and what was refused",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/mcp [on|off <id|*>]", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — list MCP servers, or turn them on or off at a safe turn boundary",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/permissions [allow|ask|block]", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — which tools ask before they run; answer for a tool or a whole class",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("@file · $ command      ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — bring a file along with @, from a list; run a command of your own with $",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/paste [drop]          ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — an image from the clipboard goes with the next prompt; drop puts it back",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("y · a · n · esc          ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — while a tool call waits: allow once, always for that tool, or refuse it",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/s [raw]                 ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — inspect conversation history (`:s` / `:s raw`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled(
					"/c | /compact [aggressive|ultra|<Nk>|set ...]",
					Style::default().fg(BRAND_CYAN),
				),
				Span::styled(
					" — compact now, switch profile, or tune a token target (`:c`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/undo [name]              ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — rollback workspace to pre-turn or named checkpoint (`:undo`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/checkpoint [save|list]   ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — snapshot workspace or list saved checkpoints",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled(
					"/prune [0..N|aggressive|ultra|all]",
					Style::default().fg(BRAND_CYAN),
				),
				Span::styled(
					" — prune stale/superseded tool outputs from context (`:prune`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/clear                   ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — clear conversation history (`:clear`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/context | /tokens       ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — inspect context tokens, message distribution, and cache budget",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/budget [turns|cost|...] ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — view or configure turn, token, and USD spend budgets (`:budget`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/diff [stat|<name>]      ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — view workspace diff or checkpoint changes (`:diff`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/verify [clippy|test]    ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — run workspace format, check, and test suite (`:verify`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/steer <directive>       ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — live steer running orchestrator or subagents (`:steer`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/swarm · /convoy · /refinery", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — Git-native DAG swarms, verified merges, /escalations, /worktrees",
					Style::default().fg(TEXT_BODY),
				),
			]),
		Line::from(vec![
			Span::styled("/proofpatch run <spec> ", Style::default().fg(BRAND_CYAN)),
			Span::styled(" — execute a bounded contract; approve with /refinery", Style::default().fg(TEXT_BODY)),
		]),
			Line::from(vec![
				Span::styled(
					"/swarm scheduler [ID] · pause ID · resume ID · start ID",
					Style::default().fg(BRAND_CYAN),
				),
				Span::styled(
					" — inspect or control process-local Convoy supervisors",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/tasks [cancel <id>]     ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — list or cancel delegated subagent tasks (`:tasks`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/queue [drop|clear|edit] ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — manage queued prompts (`:queue`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled(
					"/tab new [title] · /tabnext [n] · /tabprev [n]",
					Style::default().fg(BRAND_CYAN),
				),
				Span::styled(
					" — create or switch sessions; 2gt is the second tab, 2gT two back (Ctrl+T · gt/gT)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/tabclose [id] · /tabs · /tab list", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — safely close or list tabs; /tab switch <id> · /tab rename <title>",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/palette · /ops           ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — command palette and shared-checkout operations drawer (F2 · F3)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("/q | /quit               ", Style::default().fg(BRAND_CYAN)),
				Span::styled(
					" — exit agent harness (`:q` / `ZQ`)",
					Style::default().fg(TEXT_BODY),
				),
			]),
			Line::from(vec![
				Span::styled("vim normal (Esc): ", Style::default().fg(ACCENT_WARN)),
				Span::styled(
					"hjkl · w/b/e · 0/^/$ · gg/G · % · f/F/t/T · i/I/a/A/o/O · dd/cw/D/C/x/r/~/J · yy/p/P · u/Ctrl+R",
					Style::default().fg(TEXT_MUTED),
				),
			]),
			Line::from(vec![
				Span::styled("insert & ex (:):  ", Style::default().fg(BRAND_VIOLET)),
				Span::styled(
					"Enter send · Alt+Enter/Ctrl+J nl · Ctrl+P/N or ↑/↓ hist · :w send · :d clear draft · Ctrl+C cancel",
					Style::default().fg(TEXT_MUTED),
				),
			]),
		],
	)?;
	Ok(())
}
