//! The page's colours and its style strings.
//!
//! The colours are the terminal's palette (`crates/tui/src/theme.rs`) written as CSS: the steel
//! darks, the one flame accent, and what each kind of block is tinted with. The renderer is
//! given inline styles, which is what it was measured with.

/// The page behind everything.
pub const BG: &str = "#10141a";
/// A panel: the header, a card, the composer.
pub const PANEL: &str = "#1b2129";
/// A rule or a border.
pub const BORDER: &str = "#3e4c5e";
/// The one accent.
pub const FLAME: &str = "#ff9e42";
pub const OK: &str = "#4ade80";
pub const WARN: &str = "#f7dc68";
pub const ERR: &str = "#ff6b6b";
/// Reasoning.
pub const VIOLET: &str = "#c48dff";
pub const BRIGHT: &str = "#f4f6f9";
pub const BODY: &str = "#d9dfe7";
pub const MUTED: &str = "#a0aec0";
pub const DIM: &str = "#7c8b9e";

/// Text that keeps its line breaks, as a tool's output does.
pub const MONO: &str = "font-family:monospace;font-size:12.5px;white-space:pre-wrap;margin:0;";

/// The page: one column from the header to the composer.
pub const ROOT: &str = "display:flex;flex-direction:column;height:100vh;margin:0;background:#10141a;color:#d9dfe7;font-family:sans-serif;font-size:14px;";

/// The list of the conversation. It hangs from its bottom edge and is filled newest first, so
/// the newest block is what is seen without anyone scrolling.
pub const TRANSCRIPT: &str =
	"flex:1;overflow-y:auto;display:flex;flex-direction:column-reverse;padding:12px 16px;";

pub const COMPOSER_BOX: &str = "display:flex;align-items:flex-end;gap:8px;padding:10px 16px;border-top:1px solid #3e4c5e;background:#1b2129;";

pub const COMPOSER_INPUT: &str = "flex:1;padding:8px 10px;border-radius:6px;border:1px solid #3e4c5e;background:#10141a;color:#d9dfe7;font-family:sans-serif;font-size:14px;resize:none;";

/// The composer's place while it takes nothing: why, in the dim colour. It is as tall as the
/// composer it stands in for, so the page does not jump when it is let go.
pub const HOLD: &str =
	"flex:1;margin:0;padding:27px 10px;color:#7c8b9e;font-size:13px;font-style:italic;";

/// The header: the name, and what the session is.
pub fn header() -> String {
	format!(
		"display:flex;gap:12px;align-items:baseline;padding:10px 16px;background:{PANEL};border-bottom:1px solid {BORDER};"
	)
}

/// One block of the conversation, tinted by what it is.
pub fn block(tint: &str) -> String {
	format!(
		"padding:6px 10px;margin:4px 0;border-left:2px solid {tint};border-radius:0 6px 6px 0;background:{PANEL};white-space:pre-wrap;word-break:break-word;"
	)
}

/// The name of a block, in its tint: `❯`, `● grep`, `· title`.
pub fn label(tint: &str) -> String {
	format!("color:{tint};font-weight:bold;font-family:monospace;font-size:12.5px;")
}

/// A line of text in the page's body colour.
pub const TEXT: &str = "margin:2px 0;";

/// Text in a muted colour: what a block is under, or a line that closes a turn.
pub const MUTED_TEXT: &str = "margin:2px 0;color:#a0aec0;font-size:12.5px;";

/// What waits for the user: a call, or a notice. It sits over the composer.
pub fn ask(tint: &str) -> String {
	format!(
		"margin:0 16px 8px;padding:10px 12px;border:1px solid {tint};border-radius:6px;background:{PANEL};white-space:pre-wrap;"
	)
}

pub const ASK_ROW: &str = "display:flex;gap:8px;margin-top:8px;";

/// A button. The accent one is the answer that lets the call go ahead.
pub fn button(accent: bool) -> String {
	let (background, colour) = if accent {
		(FLAME, BG)
	} else {
		("transparent", BODY)
	};
	format!(
		"padding:6px 12px;border-radius:6px;border:1px solid {BORDER};background:{background};color:{colour};font-family:sans-serif;font-size:13px;cursor:pointer;"
	)
}

/// The line under the composer: what the agent is doing, and the session's facts. The facts
/// wrap between one another when the window is too narrow for the line.
pub const STATUS: &str = "display:flex;flex-wrap:wrap;align-items:center;gap:4px 16px;padding:5px 16px;background:#1b2129;border-top:1px solid #3e4c5e;font-size:12px;color:#a0aec0;font-family:monospace;";

/// One fact of the status line: it keeps its own width.
pub const STATUS_ITEM: &str = "white-space:nowrap;";

/// A gauge's track and its fill, for a share between nothing and all of it. Over four fifths
/// it is warn-coloured, as the terminal tints its spend.
pub fn gauge(share: f64) -> (&'static str, String) {
	let width = (share.clamp(0.0, 1.0) * 100.0).round();
	let colour = if share >= 0.8 { ERR } else { FLAME };
	let fill = format!("height:100%;width:{width}%;background:{colour};");
	(
		"display:inline-block;width:90px;height:7px;border-radius:4px;background:#10141a;overflow:hidden;vertical-align:middle;",
		fill,
	)
}
