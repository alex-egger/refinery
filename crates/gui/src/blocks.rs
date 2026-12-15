//! How each block of the conversation is drawn: by what it is, and for the model's text by what
//! its Markdown holds.
//!
//! Nothing here decides anything. A block is given what it is to show, and what it needs from
//! the page (who is speaking, and which tool outputs are shown whole), and it says how that
//! looks. The model's text is never handed to the renderer as markup: its Markdown is read into
//! blocks and inline runs, and each of those is drawn by a function here.

use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use dioxus_native::prelude::*;

use crate::{
	items::{Banner, Item, TurnFacts},
	link::{Answer, ApprovalCard, Saved},
	markdown::{Block, Doc, Inline},
	status::Live,
	style,
};

/// How many lines of a tool's output are shown before the rest waits behind a word.
pub const SHOWN: usize = 14;

// Lines drawn as icons, each in a square of 24, in the stroke of the colour it is given.
const LINE_PLUS: &str = "M12 5v14M5 12h14";
const LINE_SEND: &str = "M12 19V5M5 12l7-7 7 7";
const LINE_TERMINAL: &str = "M4 17l6-6-6-6M12 19h8";
const LINE_CHECK: &str = "M20 6L9 17l-5-5";
const LINE_X: &str = "M18 6L6 18M6 6l12 12";
const LINE_ALERT: &str = "m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3ZM12 9v4M12 17h.01";
const LINE_SPARKLE: &str = "M12 3l1.9 5.1L20 10l-6.1 1.9L12 17l-1.9-5.1L4 10l6.1-1.9z";
const LINE_CHAT: &str = "M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z";
const LINE_CLOCK: &str = "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20zM12 7v5l3 2";

/// A text with nothing in it, for a block that was given none.
static NOTHING_SAID: LazyLock<Doc> = LazyLock::new(Doc::default);

/// A line drawn as an icon, of the size given and in the colour given.
fn icon(line: &str, colour: &str, size: f32) -> Element {
	rsx! {
		svg {
			width: "{size}",
			height: "{size}",
			view_box: "0 0 24 24",
			fill: "none",
			stroke: "{colour}",
			stroke_width: "1.9",
			stroke_linecap: "round",
			stroke_linejoin: "round",
			path { d: "{line}" }
		}
	}
}

/// A text cut to at most `max` characters, with an ellipsis where it was cut. The renderer
/// draws no ellipsis of its own, so one is put here.
pub fn cut(text: &str, max: usize) -> String {
	let mut chars = text.chars();
	let head: String = chars.by_ref().take(max).collect();
	if chars.next().is_some() {
		format!("{head}…")
	} else {
		head
	}
}

/// When a saved conversation was last written, as far as the minute: the store keeps a
/// timestamp, and its first sixteen characters are the day and the time.
fn when(kept: &str) -> String {
	kept.chars().take(16).collect::<String>().replace('T', " ")
}

/// What a tool was given, as it is shown: short arguments on one line as they came, and long
/// ones laid out a line a field.
fn given(arguments: &str) -> String {
	if arguments.chars().count() <= 72 {
		return arguments.to_string();
	}
	match serde_json::from_str::<serde_json::Value>(arguments) {
		Ok(value) => {
			serde_json::to_string_pretty(&value).unwrap_or_else(|_| arguments.to_string())
		}
		Err(_) => arguments.to_string(),
	}
}

/// What a block needs from the page that draws it.
pub struct Look<'a> {
	/// The model this session answers through, for the name over what it said.
	pub model: &'a str,
	/// The tool results whose whole output is shown.
	pub open: &'a HashSet<u64>,
	/// The way to show the whole of a tool's output, or less of it.
	pub show_all: Callback<u64, ()>,
	/// The block that came in last, which is the one that arrives with a fade.
	pub arrived: Option<u64>,
}

impl Look<'_> {
	/// The name over what the model said.
	fn speaker(&self) -> &str {
		if self.model.is_empty() {
			"refinery"
		} else {
			self.model
		}
	}
}

/// One block of the conversation. What the user asked is its own block, set to the right.
///
/// The last block to come in fades in, from the stylesheet, and no other: the list is drawn
/// newest first, so a block that arrives moves every other one, and a block that moves has its
/// animation started again. A fade on them all would blank the conversation each time something
/// is committed.
pub fn entry(id: u64, item: &Item, doc: Option<&Doc>, look: &Look) -> Element {
	let class = if look.arrived == Some(id) {
		"arrive"
	} else {
		""
	};
	match item {
		Item::User { text } => rsx! {
			div { class: "{class}", key: "{id}", style: "{style::ASKED}", "{text}" }
		},
		other => rsx! {
			div {
				class: "{class}",
				key: "{id}",
				style: "{style::BLOCK}",
				{inside(id, other, doc, look)}
			}
		},
	}
}

fn inside(id: u64, item: &Item, doc: Option<&Doc>, look: &Look) -> Element {
	match item {
		Item::User { .. } => rsx! {},
		Item::Banner(opened) => opened_with(opened),
		Item::Assistant { .. } => said(look.speaker(), doc.unwrap_or(&NOTHING_SAID)),
		Item::Reasoning { text } => thinking(text),
		Item::ToolCall { name, arguments } => call(name, arguments),
		Item::ToolResult {
			name,
			is_error,
			elapsed,
			body,
		} => result(id, name, *is_error, *elapsed, body, look),
		Item::Note { title, body } => note(title, body),
		Item::NoteLine { title, rest } => note_line(title, rest),
		Item::Error { message } => went_wrong(message),
		Item::Footer(facts) => closed(facts),
	}
}

/// The welcome card a session opens with.
fn opened_with(opened: &Banner) -> Element {
	let count = opened.total_tool_count;
	rsx! {
		div { style: "{style::BANNER}",
			div { style: "{style::BANNER_TITLE}", "A session in {opened.workspace}" }
			div { style: "{style::BANNER_LINE}",
				"refinery {opened.version} · {opened.model} through {opened.provider} · {count} tools"
			}
			div { style: "{style::BANNER_LINE}", "{opened.endpoint}" }
			for (server, tools) in &opened.mcp_connected {
				div { style: "{style::BANNER_LINE}", "{server} · {tools} tools" }
			}
			for warning in &opened.warnings {
				div { style: "{style::BANNER_WARN}", "{warning}" }
			}
		}
	}
}

/// What the model said: its name over it, and its text as the Markdown it is.
fn said(speaker: &str, doc: &Doc) -> Element {
	rsx! {
		div {
			div { style: "{style::SAID_BY}",
				{icon(LINE_SPARKLE, style::FLAME, 13.0)}
				"{speaker}"
			}
			{markdown(doc)}
		}
	}
}

/// What the model reasoned.
fn thinking(text: &str) -> Element {
	rsx! {
		div { style: "{style::THINKING}",
			div { style: "{style::THINKING_NAME}", "Thinking" }
			div { style: "{style::THINKING_TEXT}", "{text}" }
		}
	}
}

/// A call of a tool, before it has come back.
fn call(name: &str, arguments: &str) -> Element {
	let shown = given(arguments);
	rsx! {
		div { style: "{style::TOOL}",
			div { style: "{style::TOOL_HEAD}",
				{icon(LINE_TERMINAL, style::FLAME, 14.0)}
				span { style: "{style::TOOL_NAME}", "{name}" }
			}
			if !shown.is_empty() {
				div { style: "{style::TOOL_ARGS}", "{shown}" }
			}
		}
	}
}

/// What a tool gave back: how it went, how long it took, and its output, of which a long one
/// waits behind a word.
fn result(
	id: u64,
	name: &str,
	is_error: bool,
	elapsed: Option<Duration>,
	body: &[String],
	look: &Look,
) -> Element {
	let show_all = look.show_all;
	let open = look.open.contains(&id);
	let shown = &body[..if open {
		body.len()
	} else {
		SHOWN.min(body.len())
	}];
	let how = if is_error { "failed" } else { "done" };
	let took = elapsed.map(refinery_tui::format_duration);
	let nothing = if is_error {
		"nothing came back"
	} else {
		"no output"
	};
	let more = if open {
		"Show less".to_string()
	} else {
		format!("Show all {} lines", body.len())
	};
	rsx! {
		div { style: "{style::TOOL}",
			div { style: "{style::TOOL_HEAD}",
				{icon(if is_error { LINE_X } else { LINE_CHECK }, style::went(is_error), 14.0)}
				span { style: "{style::TOOL_NAME}", "{name}" }
				span { style: "{style::TOOL_TAG}", "{how}" }
				if let Some(took) = took {
					span { style: "{style::TOOL_TAG_FAR}", "{took}" }
				}
			}
			if body.is_empty() {
				div { style: "{style::NOTHING}", "{nothing}" }
			} else {
				div { style: "{style::TOOL_OUT}",
					for line in shown {
						div { style: "{style::OUT_LINE}", "{line}" }
					}
				}
				if body.len() > SHOWN {
					button {
						class: "more",
						style: "{style::MORE}",
						onclick: move |_| show_all.call(id),
						"{more}"
					}
				}
			}
		}
	}
}

/// A note: what the harness says about itself.
fn note(title: &str, body: &[String]) -> Element {
	rsx! {
		div { style: "{style::NOTE}",
			div { style: "{style::NOTE_NAME}", "{title}" }
			for line in body {
				div { style: "{style::NOTE_TEXT}", "{line}" }
			}
		}
	}
}

/// A note short enough to be one line.
fn note_line(title: &str, rest: &str) -> Element {
	rsx! {
		div { style: "{style::NOTE}",
			span { style: "{style::NOTE_NAME}", "{title}" }
			span { style: "{style::NOTE_REST}", "  {rest}" }
		}
	}
}

/// Something that went wrong.
fn went_wrong(message: &str) -> Element {
	rsx! {
		div { style: "{style::ERROR}",
			div { style: "{style::TOOL_HEAD}",
				{icon(LINE_ALERT, style::ERR, 16.0)}
				"{message}"
			}
		}
	}
}

/// The line that closes a turn.
fn closed(facts: &TurnFacts) -> Element {
	let numbers = facts.numbers();
	rsx! {
		div {
			div { style: "{style::FOOTER}",
				div { style: "{style::FOOTER_RULE}" }
				"{numbers}"
				div { style: "{style::FOOTER_RULE}" }
			}
			if let Some(note) = &facts.note {
				div { style: "{style::FOOTER_NOTE}", "{note}" }
			}
		}
	}
}

/// What is on the screen before it is committed.
pub fn live(live: &Live, speaker: &str) -> Element {
	match live {
		Live::None => rsx! {},
		Live::Reasoning { text } => arriving(thinking(text)),
		Live::Text { markdown } => {
			let doc = crate::markdown::read(markdown);
			arriving(said(speaker, &doc))
		}
		Live::ToolArgs { name, json } => arriving(rsx! {
			div { style: "{style::TOOL}",
				div { style: "{style::TOOL_HEAD}",
					{icon(LINE_TERMINAL, style::FLAME, 14.0)}
					span { style: "{style::TOOL_NAME}", "{name}" }
					span { style: "{style::TOOL_TAG_FAR}", "sending its arguments" }
				}
				div { style: "{style::TOOL_ARGS}", "{json}" }
			}
		}),
		Live::Backoff {
			label,
			attempt,
			max_attempts,
			remaining,
			summary,
			..
		} => {
			let left = refinery_tui::format_duration(*remaining);
			arriving(rsx! {
				div { style: "{style::WAIT}",
					div { "{label} · attempt {attempt}/{max_attempts} · {left} left" }
					if !summary.is_empty() {
						div { style: "{style::ALONE_TEXT}", "{summary}" }
					}
				}
			})
		}
	}
}

/// What has not been committed yet, in its place at the foot of the conversation.
fn arriving(inside: Element) -> Element {
	rsx! {
		div { style: "{style::LIVE}", {inside} }
	}
}

/// A call that waits for the user, and the answers.
pub fn ask(card: &ApprovalCard, answer_with: Callback<Answer, ()>) -> Element {
	rsx! {
		div { style: "{style::ASK}",
			div { style: "{style::TOOL_HEAD}",
				{icon(LINE_ALERT, style::WARN, 18.0)}
				span { style: "{style::ASK_NAME}", "{card.tool} wants your answer" }
			}
			if let Some(command) = &card.command {
				div { style: "{style::ASK_CODE}", "{command}" }
			}
			for line in &card.about {
				div { style: "{style::ASK_HOW}", "{line}" }
			}
			div { style: "{style::ASK_ROW}",
				button {
					class: "answer yes",
					style: "{style::ASK_YES}",
					onclick: move |_| answer_with.call(Answer::Once),
					"Allow once"
				}
				if card.remembers {
					button {
						class: "answer no",
						style: "{style::ASK_NO}",
						onclick: move |_| answer_with.call(Answer::Always),
						"Allow always for this tool"
					}
				}
				button {
					class: "answer refuse",
					style: "{style::ASK_REFUSE}",
					onclick: move |_| answer_with.call(Answer::Refuse),
					"Deny"
				}
			}
		}
	}
}

/// One conversation saved for this workspace, as the way to take it up again.
pub fn saved(one: &Saved, take_up: Callback<i64, ()>) -> Element {
	let id = one.id;
	let title = if one.title.is_empty() {
		"(untitled)".to_string()
	} else {
		cut(&one.title, 30)
	};
	let meta = format!("{} turns · {}", one.turns, when(&one.updated_at));
	rsx! {
		button {
			class: "saved",
			style: "{style::SAVED}",
			onclick: move |_| take_up.call(id),
			div { class: "saved-title", style: "{style::SAVED_TITLE}", "{title}" }
			div { style: "{style::SAVED_META}", "{meta}" }
		}
	}
}

/// The button that begins a conversation. In the side it is as wide as the side; in the bar
/// over the conversation, where there is no side, it is as wide as what it says.
pub fn fresh(begin: Callback<()>, in_the_side: bool) -> Element {
	let look = if in_the_side {
		&style::WAY
	} else {
		&style::WAY_IN_A_ROW
	};
	rsx! {
		button {
			class: "way",
			style: "{look}",
			onclick: move |_| begin.call(()),
			{icon(LINE_PLUS, style::TEXT_2, 15.0)}
			"New chat"
		}
	}
}

/// The icon in the page's mark.
pub fn mark() -> Element {
	icon(LINE_SPARKLE, style::BG, 15.0)
}

/// The icon of the send.
pub fn send(colour: &str) -> Element {
	icon(LINE_SEND, colour, 15.0)
}

/// The clock, beside how long something took.
pub fn clock(colour: &str, size: f32) -> Element {
	icon(LINE_CLOCK, colour, size)
}

/// A chat, beside the list of what was saved.
pub fn chat(colour: &str, size: f32) -> Element {
	icon(LINE_CHAT, colour, size)
}

/// A text as the Markdown it is.
pub fn markdown(doc: &Doc) -> Element {
	blocks(&doc.blocks)
}

fn blocks(list: &[Block]) -> Element {
	rsx! {
		div {
			for block in list {
				{one(block)}
			}
		}
	}
}

fn one(block: &Block) -> Element {
	match block {
		Block::Paragraph(text) => paragraph(text),
		Block::Heading { level, text } => heading(*level, text),
		Block::Code { lang, text } => code(lang, text),
		Block::List { ordered, items } => list(*ordered, items),
		Block::Quote(inside) => quote(inside),
		Block::Table { header, rows } => table(header, rows),
		Block::Rule => rsx! {
			div { style: "{style::RULE}" }
		},
	}
}

/// A paragraph, a line for each of its breaks.
fn paragraph(text: &[Inline]) -> Element {
	let mut lines: Vec<&[Inline]> = Vec::new();
	let mut start = 0;
	for (at, inline) in text.iter().enumerate() {
		if matches!(inline, Inline::Break) {
			lines.push(&text[start..at]);
			start = at + 1;
		}
	}
	lines.push(&text[start..]);
	rsx! {
		div { style: "{style::P}",
			for line in lines.iter() {
				{on_a_line(line)}
			}
		}
	}
}

fn heading(level: u8, text: &[Inline]) -> Element {
	let look = match level {
		1 => &style::H1,
		2 => &style::H2,
		3 => &style::H3,
		4 => &style::H4,
		5 => &style::H5,
		_ => &style::H6,
	};
	rsx! {
		div { style: "{look}", {run(text)} }
	}
}

fn code(lang: &str, text: &str) -> Element {
	rsx! {
		div { style: "{style::CODE_BLOCK}",
			if !lang.is_empty() {
				div { style: "{style::CODE_LANG}", "{lang}" }
			}
			div { style: "{style::CODE_TEXT}", "{text}" }
		}
	}
}

fn list(ordered: bool, items: &[Vec<Block>]) -> Element {
	rsx! {
		div { style: "{style::LIST}",
			for (at, item) in items.iter().enumerate() {
				div { style: "{style::LIST_ITEM}",
					span { style: "{style::LIST_MARK}", "{marker(ordered, at)}" }
					div { style: "{style::LIST_BODY}", {blocks(item)} }
				}
			}
		}
	}
}

fn marker(ordered: bool, at: usize) -> String {
	if ordered {
		format!("{}.", at + 1)
	} else {
		"•".to_string()
	}
}

fn quote(inside: &[Block]) -> Element {
	rsx! {
		div { style: "{style::QUOTE}", {blocks(inside)} }
	}
}

fn table(header: &[Vec<Inline>], rows: &[Vec<Vec<Inline>>]) -> Element {
	rsx! {
		div { style: "{style::TABLE}",
			div { style: "{style::TABLE_HEAD}",
				for cell in header {
					div { style: "{style::CELL}", {run(cell)} }
				}
			}
			for row in rows {
				div { style: "{style::TABLE_ROW}",
					for cell in row {
						div { style: "{style::CELL}", {run(cell)} }
					}
				}
			}
		}
	}
}

/// A run of inline text on a line of its own.
fn on_a_line(text: &[Inline]) -> Element {
	rsx! {
		div { style: "{style::RUN}", {run(text)} }
	}
}

/// A run of inline text: one span holding spans, so it sits in a line with what is around it.
fn run(text: &[Inline]) -> Element {
	rsx! {
		span {
			for inline in text {
				{word(inline)}
			}
		}
	}
}

fn word(inline: &Inline) -> Element {
	match inline {
		Inline::Text(text) => rsx! {
			span { "{text}" }
		},
		Inline::Code(text) => rsx! {
			span { style: "{style::CODE_WORD}", "{text}" }
		},
		Inline::Strong(inside) => rsx! {
			span { style: "{style::STRONG}", {run(inside)} }
		},
		Inline::Emphasis(inside) => rsx! {
			span { style: "{style::ITALIC}", {run(inside)} }
		},
		Inline::StrikeThrough(inside) => rsx! {
			span { style: "{style::STRIKE}", {run(inside)} }
		},
		Inline::Link { text, url } => rsx! {
			span {
				span { style: "{style::LINK}", {run(text)} }
				span { style: "{style::LINK_WHERE}", " ({url})" }
			}
		},
		Inline::Break => rsx! {},
	}
}
