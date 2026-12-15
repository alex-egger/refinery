//! The page's colours, its type and its style strings.
//!
//! The colours are the terminal's palette (`crates/tui/src/theme.rs`) made into a dark theme for
//! a window: steel darks, the one flame accent, and a tint for each thing that needs one. Every
//! rule is one string the renderer is given inline, which is how it was measured. Only what the
//! renderer is known to draw is used: flexbox, borders, backgrounds, and type.

use std::sync::LazyLock;

/// One rule of the page: built once from its parts, the first time it is drawn.
pub struct Rule(LazyLock<String>);

impl std::fmt::Display for Rule {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str(&self.0)
	}
}

/// A rule built once from its parts.
macro_rules! rule {
	($($part:expr),* $(,)?) => {
		Rule(LazyLock::new(|| [$($part),*].concat()))
	};
}

// The darks, one behind another: the page, a panel, a card, and what is cut into a card.
pub const BG: &str = "#0f1216";
pub const PANEL: &str = "#14181e";
pub const CARD: &str = "#191e26";
pub const WELL: &str = "#0b0e12";

/// A rule or a border.
pub const LINE: &str = "#272e39";
pub const LINE_SOFT: &str = "#1f252e";

/// The text, bright to dim.
pub const TEXT: &str = "#e7ebf0";
pub const TEXT_2: &str = "#a9b3c0";
pub const TEXT_3: &str = "#7b8797";

/// The one accent, and the room it is shown in.
pub const FLAME: &str = "#ff9e42";
pub const FLAME_SOFT: &str = "#2a2014";
pub const FLAME_LINE: &str = "#5a4426";

pub const OK: &str = "#4ade80";
pub const WARN: &str = "#f7dc68";
pub const WARN_SOFT: &str = "#2a2614";
pub const WARN_LINE: &str = "#6b6234";
pub const ERR: &str = "#ff7b72";
pub const ERR_SOFT: &str = "#2a1719";
pub const ERR_LINE: &str = "#7a2e33";
/// Reasoning.
pub const VIOLET: &str = "#c48dff";
pub const VIOLET_SOFT: &str = "#1e1a2b";

/// The page's two typefaces. Each begins with the one the page is drawn for, then names what a
/// desktop ships as its own, so the window sits beside the desktop's other windows. The last
/// family before the generic one is the renderer's last resort, and it reads soft at these
/// sizes: on the machine the window was first drawn on, nothing else was installed, and every
/// word came out in it until the desktop's own fonts were named.
pub const SANS: &str = "Inter, \"Adwaita Sans\", \"Noto Sans\", \"Segoe UI\", Cantarell, Ubuntu, Roboto, \"Helvetica Neue\", \"DejaVu Sans\", sans-serif";
pub const MONO: &str = "\"JetBrains Mono\", \"Cascadia Code\", \"SF Mono\", Menlo, Consolas, \"Adwaita Mono\", \"Noto Sans Mono\", \"DejaVu Sans Mono\", monospace";

/// The thumb of a list's scrollbar, in the colour of the page's lines, on no track. The renderer
/// draws one only once the list has been scrolled, and takes it away after a moment.
pub const THUMB: &str = "scrollbar-color:#4d5b74 transparent;";

/// How wide the conversation is at the most, so a line is never long to read.
pub const COLUMN: &str = "max-width:800px;";

/// The page: the list of conversations at the side, and the conversation itself.
pub static ROOT: Rule = rule!(
	"display:flex;flex-direction:row;height:100vh;margin:0;background:",
	BG,
	";color:",
	TEXT,
	";font-family:",
	SANS,
	";font-size:14px;line-height:1.55;"
);

/// The side: what the session is, the conversations saved for it, and the way to a new one.
pub static SIDE: Rule = rule!(
	"width:236px;flex-shrink:0;display:flex;flex-direction:column;background:",
	PANEL,
	";border-right:1px solid ",
	LINE_SOFT,
	";"
);

/// A padded part of the side.
pub const SIDE_PART: &str = "padding:0 14px;";

/// The name of the app, beside its mark.
pub static BRAND: Rule =
	rule!("display:flex;align-items:center;gap:9px;padding:16px 16px 12px;");

/// The mark: a rounded square in the accent, with the first letter of the name in the dark of the page.
pub static MARK: Rule = rule!(
	"width:26px;height:26px;border-radius:8px;background:",
	FLAME,
	";color:",
	BG,
	";font-weight:700;font-size:15px;display:flex;align-items:center;justify-content:center;"
);

pub static BRAND_NAME: Rule = rule!("color:", TEXT, ";font-weight:700;font-size:15px;");

/// A button that is a way to something when it stands in a row: as wide as what it says.
pub static WAY_IN_A_ROW: Rule = rule!(
	"display:inline-flex;align-items:center;gap:6px;padding:6px 12px;border-radius:999px;border:1px solid ",
	LINE,
	";background:",
	CARD,
	";color:",
	TEXT,
	";font-family:",
	SANS,
	";font-size:13px;cursor:pointer;white-space:nowrap;"
);

/// A button that is a way to something: on a raised ground, in the text's colour.
pub static WAY: Rule = rule!(
	"display:flex;align-items:center;gap:8px;width:100%;padding:8px 12px;border-radius:10px;border:1px solid ",
	LINE,
	";background:",
	CARD,
	";color:",
	TEXT,
	";font-family:",
	SANS,
	";font-size:13.5px;text-align:left;cursor:pointer;"
);

/// The accent's colour, for what a way begins with.
pub const ACCENT: &str = "color:#ff9e42;font-weight:700;margin-right:6px;";

/// The name over a list in the side.
pub static SIDE_LABEL: Rule = rule!(
	"padding:20px 4px 6px;color:",
	TEXT_3,
	";font-size:11px;font-weight:600;letter-spacing:1px;"
);

/// What the side says when its list is empty.
pub static SIDE_EMPTY: Rule = rule!("padding:4px;color:", TEXT_3, ";font-size:12.5px;");

/// The list of the conversations saved for this workspace, newest first. It takes what is left
/// of the side's height.
pub static SAVED_LIST: Rule = rule!(
	"flex:1;min-height:0;overflow-y:auto;display:flex;flex-direction:column;gap:2px;padding:0 8px;",
	THUMB
);

/// One saved conversation, as a way to take it up again.
pub static SAVED: Rule = rule!(
	"display:block;padding:7px 10px;border-radius:9px;border:none;background:transparent;color:",
	TEXT_2,
	";font-family:",
	SANS,
	";text-align:left;cursor:pointer;"
);

/// A saved conversation's title, on one line.
pub static SAVED_TITLE: Rule = rule!("font-size:13px;white-space:nowrap;overflow:hidden;");

/// What a saved conversation did: how many turns, and when it was last written.
pub static SAVED_META: Rule = rule!("color:", TEXT_3, ";font-size:11.5px;margin-top:1px;");

/// The foot of the side: what this session answers through and what it has spent.
pub static SIDE_FOOT: Rule = rule!(
	"margin:12px 14px;padding:12px;border-radius:12px;border:1px solid ",
	LINE_SOFT,
	";background:",
	CARD,
	";"
);

/// The model this session answers through.
pub static FOOT_MODEL: Rule = rule!("color:", TEXT, ";font-weight:600;font-size:13px;");

/// Who gives it.
pub static FOOT_PROVIDER: Rule = rule!("color:", TEXT_3, ";font-size:11.5px;margin-top:1px;");

/// A line of the side's foot: a dim name at the left, what it says at the right.
pub static FACT: Rule = rule!(
	"display:flex;justify-content:space-between;gap:8px;margin-top:6px;font-size:12px;color:",
	TEXT_3,
	";"
);

/// What a line of the foot says.
pub const FACT_SAYS: &str = "color:#a9b3c0;";

/// The conversation's own part of the page.
pub const MAIN: &str = "flex:1;min-width:0;display:flex;flex-direction:column;height:100vh;";

/// The bar over the conversation: the workspace, and what the session is.
pub static BAR: Rule = rule!(
	"flex-shrink:0;display:flex;flex-wrap:wrap;align-items:center;gap:6px 8px;padding:9px 20px;background:",
	PANEL,
	";border-bottom:1px solid ",
	LINE_SOFT,
	";"
);

/// One fact of the bar, in a small rounded case.
pub static CHIP: Rule = rule!(
	"padding:2px 9px;border-radius:999px;border:1px solid ",
	LINE_SOFT,
	";background:",
	CARD,
	";color:",
	TEXT_2,
	";font-size:12px;white-space:nowrap;"
);

/// The name of the workspace, the first thing in the bar.
pub static BAR_NAME: Rule = rule!("color:", TEXT, ";font-weight:600;font-size:13.5px;");

/// What pushes the rest of a row to its right end.
pub const SPRING: &str = "flex:1;";

/// The conversation. It hangs from its bottom edge and is filled newest first, so the newest
/// block is what is seen without anyone scrolling; every block is kept to the column's width.
pub static TRANSCRIPT: Rule = rule!(
	"flex:1;min-height:0;overflow-y:auto;display:flex;flex-direction:column-reverse;align-items:center;padding:18px 20px 6px;",
	THUMB
);

/// What every block of the conversation has: the column's width, and room above it.
pub static BLOCK: Rule = rule!("width:100%;", COLUMN, "flex-shrink:0;margin-bottom:14px;");

/// The name of who said what: the model, in its small way.
pub static SAID_BY: Rule = rule!(
	"display:flex;align-items:center;gap:6px;color:",
	TEXT_2,
	";font-weight:600;font-size:12.5px;margin-bottom:5px;"
);

/// A line of a paragraph: its spaces and breaks kept, its long words wrapped.
pub const RUN: &str = "white-space:pre-wrap;word-break:break-word;";

/// The welcome card a session opens with: the session and what it was given.
pub static BANNER: Rule = rule!(
	"padding:12px 14px;border-radius:12px;border:1px solid ",
	LINE_SOFT,
	";background:",
	CARD,
	";"
);

pub static BANNER_TITLE: Rule = rule!("color:", TEXT, ";font-weight:600;font-size:14px;");

pub static BANNER_LINE: Rule = rule!("color:", TEXT_2, ";font-size:12.5px;margin-top:3px;");

pub static BANNER_WARN: Rule = rule!("color:", WARN, ";font-size:12.5px;margin-top:5px;");

/// What the user asked: a rounded case at the right of the column, on a raised ground. It is
/// its own block in the conversation, set to the right end of the column.
pub static ASKED: Rule = rule!(
	"flex-shrink:0;align-self:flex-end;max-width:82%;margin-bottom:14px;padding:9px 13px;border-radius:14px;border:1px solid ",
	LINE,
	";background:",
	CARD,
	";color:",
	TEXT,
	";white-space:pre-wrap;word-break:break-word;"
);

/// A paragraph of the model's text.
pub const P: &str = "margin:0 0 9px;white-space:pre-wrap;word-break:break-word;";

/// A heading in the model's text, by its level: larger and bold, and less so the deeper it is.
pub static H1: Rule = rule!(
	"margin:16px 0 8px;font-size:20px;font-weight:700;color:",
	TEXT,
	";"
);
pub static H2: Rule = rule!(
	"margin:14px 0 7px;font-size:17px;font-weight:700;color:",
	TEXT,
	";"
);
pub static H3: Rule = rule!(
	"margin:12px 0 6px;font-size:15.5px;font-weight:600;color:",
	TEXT,
	";"
);
pub static H4: Rule =
	rule!("margin:10px 0 5px;font-size:14.5px;font-weight:600;color:#e7ebf0;");
pub static H5: Rule = rule!(
	"margin:10px 0 5px;font-size:14px;font-weight:600;color:",
	TEXT_2,
	";"
);
pub static H6: Rule = rule!(
	"margin:10px 0 5px;font-size:13.5px;font-weight:600;color:",
	TEXT_3,
	";"
);

pub const STRONG: &str = "font-weight:700;";
pub const ITALIC: &str = "font-style:italic;";
pub const STRIKE: &str = "text-decoration:line-through;";

/// A word of code in a sentence.
pub static CODE_WORD: Rule = rule!(
	"padding:1px 5px;border-radius:5px;background:",
	WELL,
	";border:1px solid ",
	LINE_SOFT,
	";color:#ffb86b;font-family:",
	MONO,
	";font-size:12.5px;"
);

/// A link: its text in a link's colour, and where it goes, in the dim, after it.
pub const LINK: &str = "color:#8ab4f8;text-decoration:underline;";
pub static LINK_WHERE: Rule = rule!("color:", TEXT_3, ";font-size:12px;");

/// A block of code: cut into the card, in the monospace, with the language it names over it.
pub static CODE_BLOCK: Rule = rule!(
	"margin:6px 0 10px;padding:10px 12px;border-radius:10px;border:1px solid ",
	LINE_SOFT,
	";background:",
	WELL,
	";"
);

pub static CODE_LANG: Rule = rule!(
	"color:",
	TEXT_3,
	";font-size:11px;letter-spacing:0.5px;margin-bottom:4px;"
);

pub static CODE_TEXT: Rule = rule!(
	"color:#d5dde6;font-family:",
	MONO,
	";font-size:12.5px;line-height:1.5;white-space:pre-wrap;word-break:break-all;"
);

/// A list, and one of its items: the marker in its own narrow column, so the text lines up.
pub const LIST: &str = "margin:0 0 9px;";
pub const LIST_ITEM: &str = "display:flex;align-items:flex-start;margin-bottom:3px;";
pub static LIST_MARK: Rule = rule!(
	"width:22px;flex-shrink:0;color:",
	TEXT_3,
	";font-size:13px;text-align:right;padding-right:7px;"
);
pub const LIST_BODY: &str = "flex:1;min-width:0;";

/// A quotation: a rule at its left, and its text a little dim.
pub static QUOTE: Rule = rule!(
	"margin:4px 0 10px;padding:2px 0 2px 12px;border-left:2px solid ",
	VIOLET,
	";color:",
	TEXT_2,
	";"
);

/// A table: rows of cells with a rule under each, the first row the names.
pub static TABLE: Rule = rule!(
	"margin:4px 0 10px;border:1px solid ",
	LINE_SOFT,
	";border-radius:10px;overflow:hidden;"
);
pub static TABLE_ROW: Rule = rule!(
	"display:flex;align-items:flex-start;border-bottom:1px solid ",
	LINE_SOFT,
	";"
);
pub static TABLE_HEAD: Rule = rule!(
	"display:flex;align-items:flex-start;border-bottom:1px solid ",
	LINE,
	";background:",
	PANEL,
	";font-weight:600;"
);
pub const CELL: &str = "flex:1;min-width:0;padding:6px 10px;font-size:13px;white-space:pre-wrap;word-break:break-word;";

/// A rule across the column.
pub static RULE: Rule = rule!("height:1px;background:", LINE, ";margin:12px 0;");

/// What the model reasoned: its own tint, and a name over it.
pub static THINKING: Rule = rule!(
	"padding:9px 12px;border-radius:10px;border:1px solid ",
	LINE_SOFT,
	";border-left:2px solid ",
	VIOLET,
	";background:",
	VIOLET_SOFT,
	";"
);

/// The name over what the model reasoned.
pub static THINKING_NAME: Rule = rule!(
	"color:",
	VIOLET,
	";font-weight:600;font-size:12px;margin-bottom:3px;"
);

pub static THINKING_TEXT: Rule = rule!(
	"color:",
	TEXT_2,
	";font-size:13px;white-space:pre-wrap;word-break:break-word;"
);

/// A call of a tool: the tool's name in the monospace, and what it was given under it.
pub static TOOL: Rule = rule!(
	"padding:8px 12px;border-radius:10px;border:1px solid ",
	LINE_SOFT,
	";background:",
	CARD,
	";"
);

/// The first row of a tool's card: its name, and how it went.
pub const TOOL_HEAD: &str = "display:flex;align-items:center;gap:8px;";

/// The tool's name.
pub static TOOL_NAME: Rule = rule!(
	"color:",
	TEXT,
	";font-family:",
	MONO,
	";font-size:12.5px;font-weight:600;"
);

/// A small dim word in a card's first row: how it went, and how long it took.
pub static TOOL_TAG: Rule = rule!("color:", TEXT_3, ";font-size:11.5px;");

/// The word pushed to the right end of the row.
pub static TOOL_TAG_FAR: Rule = rule!("margin-left:auto;color:", TEXT_3, ";font-size:11.5px;");

/// What a tool was given: its arguments, in the monospace, cut into the card.
pub static TOOL_ARGS: Rule = rule!(
	"margin-top:6px;padding:7px 9px;border-radius:7px;background:",
	WELL,
	";color:",
	TEXT_2,
	";font-family:",
	MONO,
	";font-size:12px;white-space:pre-wrap;word-break:break-all;"
);

/// What a tool gave back: its output, one line each, in the monospace, cut into the card.
pub static TOOL_OUT: Rule = rule!(
	"margin-top:6px;padding:7px 9px;border-radius:7px;background:",
	WELL,
	";font-family:",
	MONO,
	";font-size:12px;line-height:1.45;color:#c3ccd6;white-space:pre-wrap;word-break:break-all;"
);

/// A line of a tool's output. An empty one keeps its height.
pub const OUT_LINE: &str = "min-height:1.45em;";

/// The way to see the whole of a long output, or less of it: a word in the accent.
pub static MORE: Rule = rule!(
	"margin-top:5px;padding:0;border:none;background:transparent;color:#ff9e42;font-family:",
	SANS,
	";font-size:12px;cursor:pointer;text-align:left;"
);

/// A tool that gave nothing back.
pub static NOTHING: Rule = rule!(
	"margin-top:5px;color:",
	TEXT_3,
	";font-size:12px;font-style:italic;"
);

/// A note: what the harness says about itself. Dim, and small.
pub static NOTE: Rule = rule!(
	"padding:6px 12px;border-left:2px solid ",
	LINE,
	";font-size:12.5px;"
);

/// A note's name.
pub static NOTE_NAME: Rule = rule!("color:", TEXT_2, ";font-weight:600;");

/// The rest of a note that is one line.
pub const NOTE_REST: &str = "color:#6f7b8a;font-size:12.5px;";

pub static NOTE_TEXT: Rule = rule!(
	"color:",
	TEXT_3,
	";font-family:",
	MONO,
	";font-size:11.5px;line-height:1.5;margin-top:2px;white-space:pre-wrap;word-break:break-word;"
);

/// Something that went wrong: its own tint, so it is not read past.
pub static ERROR: Rule = rule!(
	"padding:9px 12px;border-radius:10px;border:1px solid ",
	ERR_LINE,
	";background:",
	ERR_SOFT,
	";color:",
	ERR,
	";white-space:pre-wrap;word-break:break-word;font-size:13px;"
);

/// The line that closes a turn, between two rules: how long, what it used, what it cost.
pub static FOOTER: Rule = rule!(
	"display:flex;align-items:center;gap:10px;color:",
	TEXT_3,
	";font-size:12px;"
);

/// One of the two short rules the closing line sits between.
pub static FOOTER_RULE: Rule = rule!("flex:1;height:1px;background:", LINE_SOFT, ";");

/// Why a turn did not land on its own terms, under its closing line.
pub static FOOTER_NOTE: Rule = rule!(
	"color:",
	TEXT_3,
	";font-size:11.5px;text-align:center;margin-top:4px;"
);

/// What is on the screen before it is committed.
pub static LIVE: Rule = rule!("width:100%;", COLUMN, "flex-shrink:0;margin-bottom:14px;");

/// The model's text as it comes in.
pub const LIVE_TEXT: &str = "white-space:pre-wrap;word-break:break-word;";

/// A call's arguments as they stream.
pub static LIVE_ARGS: Rule = rule!(
	"padding:6px 0;color:",
	TEXT_2,
	";font-family:",
	MONO,
	";font-size:12px;white-space:pre-wrap;word-break:break-all;"
);

/// A rate limit backing off.
pub static WAIT: Rule = rule!(
	"padding:8px 12px;border-radius:10px;border:1px solid ",
	WARN_LINE,
	";background:",
	WARN_SOFT,
	";color:",
	WARN,
	";font-size:12.5px;"
);

/// The dock under the conversation: the composer, kept to the column and centred in it.
pub static DOCK: Rule = rule!(
	"flex-shrink:0;align-self:center;width:100%;",
	COLUMN,
	"padding:6px 20px 8px;"
);

/// What waits for the user in the dock's place, kept to the column and centred in it.
pub static IN_DOCK: Rule = rule!(
	"flex-shrink:0;align-self:center;width:100%;",
	COLUMN,
	"padding:0 20px 8px;"
);

/// A call that waits for the user: what it wants, and the answers.
pub static ASK: Rule = rule!(
	"padding:12px 14px;border-radius:12px;border:1px solid ",
	WARN_LINE,
	";background:",
	WARN_SOFT,
	";"
);

/// What asks: the tool's name, in the colour of a warning.
pub static ASK_NAME: Rule = rule!("color:", WARN, ";font-weight:700;font-size:14px;");

pub static ASK_HOW: Rule = rule!("color:", TEXT_2, ";font-size:12.5px;margin-top:4px;");

/// The command a call wants to run, in the monospace, cut into the card.
pub static ASK_CODE: Rule = rule!(
	"margin-top:8px;padding:8px 10px;border-radius:8px;background:",
	WELL,
	";border:1px solid ",
	LINE_SOFT,
	";color:#ffd9a0;font-family:",
	MONO,
	";font-size:12.5px;white-space:pre-wrap;word-break:break-all;"
);

/// The answers, in a row.
pub const ASK_ROW: &str = "display:flex;flex-wrap:wrap;gap:8px;margin-top:10px;";

/// An answer that lets the call go ahead: filled with the accent.
pub static ASK_YES: Rule = rule!(
	"padding:7px 14px;border-radius:9px;border:1px solid #ff9e42;background:#ff9e42;color:",
	BG,
	";font-family:",
	SANS,
	";font-size:13px;font-weight:600;cursor:pointer;"
);

/// An answer that is not a plain yes: outlined.
pub static ASK_NO: Rule = rule!(
	"padding:7px 14px;border-radius:9px;border:1px solid ",
	LINE,
	";background:transparent;color:",
	TEXT_2,
	";font-family:",
	SANS,
	";font-size:13px;cursor:pointer;"
);

/// The answer that refuses: outlined, in the red.
pub static ASK_REFUSE: Rule = rule!(
	"padding:7px 14px;border-radius:9px;border:1px solid ",
	ERR_LINE,
	";background:transparent;color:",
	ERR,
	";font-family:",
	SANS,
	";font-size:13px;cursor:pointer;"
);

/// A notice the window has for the user.
pub static NOTICE: Rule = rule!(
	"padding:10px 14px;border-radius:12px;border:1px solid ",
	LINE,
	";background:",
	CARD,
	";color:",
	TEXT_2,
	";font-size:13px;"
);

/// A field with something drawn over it: the composer's, which has its placeholder over it.
pub const FIELD: &str = "position:relative;";

/// What the composer says before anything is written in it. The renderer draws no placeholder
/// of its own, so the page draws one over the field.
pub static PLACE: Rule = rule!(
	"position:absolute;left:18px;top:12px;color:",
	TEXT_3,
	";font-size:14.5px;pointer-events:none;"
);

/// The composer: a card the text is written in, with the send at its foot.
pub static COMPOSER: Rule = rule!(
	"padding:10px 12px 8px;border-radius:14px;border:1px solid ",
	LINE,
	";background:",
	CARD,
	";"
);

/// The composer's field.
pub static COMPOSER_TEXT: Rule = rule!(
	"display:block;width:100%;height:58px;padding:2px 4px;border:none;background:transparent;color:",
	TEXT,
	";font-family:",
	SANS,
	";font-size:14.5px;line-height:1.5;resize:none;"
);

/// The foot of the composer: a hint at the left, the send at the right.
pub const COMPOSER_FOOT: &str = "display:flex;align-items:center;gap:8px;margin-top:4px;";

/// The hint under the composer's field.
pub static HINT: Rule = rule!("flex:1;color:", TEXT_3, ";font-size:12px;");

/// The send, with something to send.
pub static SEND: Rule = rule!(
	"padding:7px 16px;border-radius:10px;border:1px solid #ff9e42;background:#ff9e42;color:",
	BG,
	";font-family:",
	SANS,
	";font-size:13px;font-weight:600;cursor:pointer;"
);

/// The send, with nothing to send: dim, and it sends nothing.
pub static SEND_DIM: Rule = rule!(
	"padding:7px 16px;border-radius:10px;border:1px solid ",
	LINE,
	";background:transparent;color:",
	TEXT_3,
	";font-family:",
	SANS,
	";font-size:13px;font-weight:600;cursor:pointer;"
);

/// The line under everything: what the agent is doing, and the session's facts.
pub static STATUS: Rule = rule!(
	"flex-shrink:0;display:flex;flex-wrap:wrap;align-items:center;gap:4px 10px;padding:6px 20px;background:",
	PANEL,
	";border-top:1px solid ",
	LINE_SOFT,
	";font-size:12px;color:",
	TEXT_2,
	";"
);

/// One fact of the status line: it keeps its own width.
pub const STATUS_ITEM: &str = "white-space:nowrap;";

/// What the agent is doing: its dot and its words on one line.
pub const ACTIVITY_ROW: &str = "display:flex;align-items:center;white-space:nowrap;";

/// The dot before what the agent is doing: lit while a turn runs.
pub const DOT: &str =
	"width:7px;height:7px;border-radius:4px;background:#ff9e42;margin-right:7px;";
pub const DOT_IDLE: &str =
	"width:7px;height:7px;border-radius:4px;background:#3b4553;margin-right:7px;";

/// The words of what the agent is doing, in the monospace, the way the terminal says them.
pub static ACTIVITY: Rule = rule!("color:", TEXT, ";font-family:", MONO, ";font-size:12px;");

/// A gauge's track and its fill, for a share between nothing and all of it. Over four fifths
/// it is red, as the terminal tints its spend.
pub fn gauge(share: f64) -> (&'static str, String) {
	let (_, fill) = bar(share);
	(
		"display:inline-block;width:64px;height:5px;border-radius:3px;background:#0b0e12;overflow:hidden;",
		fill,
	)
}

/// A gauge across the width of what holds it.
pub fn bar(share: f64) -> (&'static str, String) {
	let width = (share.clamp(0.0, 1.0) * 100.0).round();
	let colour = if share >= 0.8 { ERR } else { FLAME };
	(
		"display:block;width:100%;height:5px;border-radius:3px;background:#0b0e12;overflow:hidden;margin-top:4px;",
		format!("height:100%;width:{width}%;background:{colour};"),
	)
}

/// The boot splash and the first-run screen: a card alone where the conversation will be.
pub static ALONE: Rule = rule!(
	"width:100%;",
	COLUMN,
	"flex-shrink:0;padding:18px 20px;border-radius:14px;border:1px solid ",
	LINE_SOFT,
	";background:",
	CARD,
	";margin-bottom:14px;"
);

/// The splash's lines, as the terminal draws them.
pub static ALONE_LINE: Rule = rule!(
	"color:",
	TEXT_2,
	";font-family:",
	MONO,
	";font-size:12.5px;line-height:1.5;white-space:pre-wrap;"
);

/// A word under them: that the session is still starting.
pub static ALONE_NOTE: Rule = rule!("color:", TEXT_3, ";font-size:12.5px;margin-top:8px;");

/// What a card that stands alone says, in a paragraph.
pub static ALONE_TEXT: &str = "color:#a9b3c0;font-size:13px;line-height:1.6;margin:0;";

/// The middle of the page, for a card that stands alone in it.
pub const CENTER: &str =
	"flex:1;min-height:0;display:flex;align-items:center;justify-content:center;padding:24px;";

/// The title of a card that stands alone.
pub static ALONE_TITLE: Rule = rule!(
	"color:",
	TEXT,
	";font-size:17px;font-weight:700;margin:12px 0 8px;"
);

/// A word of the page's own advice, in the monospace, as something to type.
pub const TO_TYPE: &str = "padding:1px 6px;border-radius:5px;background:#0b0e12;border:1px solid #1f252e;color:#ffb86b;font-size:12.5px;white-space:nowrap;";

/// The page's stylesheet: what only a stylesheet can say. That is the sheet's own frame, which
/// the renderer's default leaves as a white margin of eight pixels on every side of the page;
/// how a thing changes when the pointer is over it; how the composer looks while it has the
/// keyboard's attention; and how what arrives comes in. The colours are the page's own.
pub static SHEET: Rule = Rule(LazyLock::new(|| {
	format!(
		"html, body {{ margin:0; padding:0; background:{bg}; }}
.way {{ transition: background-color 120ms ease, border-color 120ms ease; }}
.way:hover {{ background: {hover}; border-color: {line}; }}
.saved {{ transition: background-color 120ms ease; }}
.saved:hover {{ background: {card}; }}
.saved:hover .saved-title {{ color: {text}; }}
.answer, .send, .more {{ transition: background-color 120ms ease, border-color 120ms ease, color 120ms ease; }}
.yes:hover, .send:not(.idle):hover {{ background: {bright}; border-color: {bright}; }}
.no:hover {{ border-color: {line}; color: {text}; }}
.refuse:hover {{ background: #2f1b1e; }}
.send.idle:hover {{ border-color: {line}; color: {text}; }}
.more:hover {{ text-decoration: underline; }}
.composer {{ transition: border-color 120ms ease, box-shadow 120ms ease; }}
.composer:focus-within {{ border-color: #4d5b74; box-shadow: 0 0 0 3px rgba(255,158,66,0.07); }}
.busy {{ animation: pulse 1.2s ease-in-out infinite; }}
@keyframes pulse {{ 0% {{ opacity: 1; }} 50% {{ opacity: 0.25; }} 100% {{ opacity: 1; }} }}
.arrive {{ animation: rise 180ms ease-out; }}
@keyframes rise {{ from {{ opacity: 0; }} to {{ opacity: 1; }} }}
	",
		bg = BG,
		hover = "#20262f",
		line = "#3a4556",
		card = CARD,
		text = TEXT,
		bright = "#ffb05e",
	)
}));

/// The tint of a tool result's words: the green when it went, the red when it did not.
pub fn went(is_error: bool) -> &'static str {
	if is_error { ERR } else { OK }
}
