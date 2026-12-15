//! The model's text is Markdown, and the page draws it as that.

use pulldown_cmark::{BlockQuoteKind, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// A text read as Markdown: what it holds, block by block.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Doc {
	pub blocks: Vec<Block>,
}

/// One block of a text.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
	/// A paragraph. A soft line break inside it is kept as the break it was.
	Paragraph(Vec<Inline>),
	/// A heading of level 1 to 6.
	Heading { level: u8, text: Vec<Inline> },
	/// A fenced block of code, with the language it names, if any.
	Code { lang: String, text: String },
	/// A list: ordered or not, and what each of its items holds.
	List {
		ordered: bool,
		items: Vec<Vec<Block>>,
	},
	/// A quotation, block by block.
	Quote(Vec<Block>),
	/// A table: its header row, then its rows. A cell is one run of inline text.
	Table {
		header: Vec<Vec<Inline>>,
		rows: Vec<Vec<Vec<Inline>>>,
	},
	/// A thematic break: a rule across the column.
	Rule,
}

/// Text inside a block.
#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
	Text(String),
	Code(String),
	Strong(Vec<Inline>),
	Emphasis(Vec<Inline>),
	StrikeThrough(Vec<Inline>),
	/// A link. The page shows its text and where it goes, and opens nothing.
	Link {
		text: Vec<Inline>,
		url: String,
	},
	/// A line break inside a paragraph.
	Break,
}

/// Read `markdown`. What cannot be read as Markdown is shown as the text it is.
pub fn read(markdown: &str) -> Doc {
	// GitHub's Markdown is the target: tables, strikethrough and task lists
	// are each behind their own flag, and the alert quotes behind the GFM one,
	// so all four go in. Nothing else is on, and the tags the parser would
	// only emit for the rest are folded into the text around them if one ever
	// shows up all the same.
	let options = Options::ENABLE_TABLES
		| Options::ENABLE_STRIKETHROUGH
		| Options::ENABLE_TASKLISTS
		| Options::ENABLE_GFM;
	let mut frames = vec![Frame::Blocks(Blocks::Doc(Vec::new()))];
	for event in Parser::new_ext(markdown, options) {
		handled(&mut frames, event);
	}
	finished(frames)
}

/// Where events land while they stream: a frame per tag the parser opened.
/// The top frame takes what comes, and its end event closes it.
enum Frame {
	/// A run of blocks: the document itself, or the inside of a quotation, a
	/// list or one of its items.
	Blocks(Blocks),
	/// A run of inline text, with the tag it is text for.
	Run(Run),
	/// Code being read verbatim, with the language it names, if any.
	Code { lang: String, text: String },
}

/// A run of blocks being collected.
enum Blocks {
	/// The whole document.
	Doc(Vec<Block>),
	/// A quotation, and the alert kind it opens with, if it is a GFM alert.
	Quote {
		blocks: Vec<Block>,
		alert: Option<BlockQuoteKind>,
	},
	/// One item of a list, and the task box it opens with, if it has one.
	Item {
		blocks: Vec<Block>,
		task: Option<bool>,
	},
	/// A list, ordered when it has a start number, and the items read so far.
	List {
		ordered: bool,
		items: Vec<Vec<Block>>,
	},
	/// A table: its header row, its body rows, and the row being read now.
	Table {
		header: Vec<Vec<Inline>>,
		rows: Vec<Vec<Vec<Inline>>>,
		row: Vec<Vec<Inline>>,
	},
	/// Source text to keep as it was written: an HTML block, or the metadata
	/// block of a flag this reading does not pass.
	Source(String),
	/// The blocks of a tag with no block of its own here: the footnote and
	/// definition tags, which no flag this reading passes turns on. They are
	/// unfolded into the blocks around them, so their text is not lost.
	Passthrough(Vec<Block>),
}

/// A run of inline text, and the tag it is text for.
struct Run {
	kind: InlineKind,
	text: Vec<Inline>,
}

/// What a run of inline text closes into.
enum InlineKind {
	Paragraph,
	/// A heading, at the level the text carries.
	Heading(u8),
	/// One cell of a table row.
	Cell,
	Strong,
	Emphasis,
	StrikeThrough,
	/// An image or a link: the run closes into a link whose text is what the
	/// run holds, which for an image is its alt text already.
	Link {
		url: String,
	},
	/// A tag the parser only emits for flags this reading does not pass and
	/// this document has no `Inline` for. It closes by letting its text out
	/// into the run around it.
	Passthrough,
}

impl Run {
	fn of(kind: InlineKind) -> Self {
		Self {
			kind,
			text: Vec::new(),
		}
	}
}

fn handled(frames: &mut Vec<Frame>, event: Event) {
	match event {
		Event::Start(tag) => started(frames, tag),
		Event::End(end) => ended(frames, end),
		Event::Text(text) => {
			// Code takes its text verbatim, and nothing else does.
			if let Some(Frame::Code { text: code, .. }) = frames.last_mut() {
				code.push_str(&text);
			} else {
				push_inline(frames, Inline::Text(text.to_string()));
			}
		}
		Event::Code(code) => push_inline(frames, Inline::Code(code.to_string())),
		Event::InlineMath(math) | Event::DisplayMath(math) => {
			push_inline(frames, Inline::Text(math.to_string()));
		}
		Event::Html(html) => {
			if let Some(Frame::Blocks(Blocks::Source(source))) = frames.last_mut() {
				source.push_str(&html);
			} else {
				push_inline(frames, Inline::Text(html.to_string()));
			}
		}
		Event::InlineHtml(html) => push_inline(frames, Inline::Text(html.to_string())),
		Event::FootnoteReference(label) => {
			push_inline(frames, Inline::Text(format!("[^{label}]")));
		}
		Event::SoftBreak | Event::HardBreak => push_inline(frames, Inline::Break),
		Event::Rule => {
			close_run(frames);
			push_block(frames, Block::Rule);
		}
		Event::TaskListMarker(checked) => {
			if let Some(Frame::Blocks(Blocks::Item { task, .. })) = frames.last_mut() {
				*task = Some(checked);
			}
		}
	}
}

fn started(frames: &mut Vec<Frame>, tag: Tag) {
	match tag {
		Tag::Paragraph => {
			close_run(frames);
			frames.push(Frame::Run(Run::of(InlineKind::Paragraph)));
		}
		// The parser stops at six, so the clamp only keeps the type honest
		// about what a level means if a wider one ever passes a heading on.
		Tag::Heading { level, .. } => {
			close_run(frames);
			frames.push(Frame::Run(Run::of(InlineKind::Heading(
				(level as u8).min(6),
			))));
		}
		Tag::BlockQuote(alert) => {
			close_run(frames);
			frames.push(Frame::Blocks(Blocks::Quote {
				blocks: Vec::new(),
				alert,
			}));
		}
		Tag::CodeBlock(kind) => {
			close_run(frames);
			// The language is the info string's first word; the rest of the
			// line names other things the page has no use for.
			let lang = match kind {
				CodeBlockKind::Indented => String::new(),
				CodeBlockKind::Fenced(info) => info
					.split_whitespace()
					.next()
					.unwrap_or_default()
					.to_owned(),
			};
			frames.push(Frame::Code {
				lang,
				text: String::new(),
			});
		}
		Tag::HtmlBlock | Tag::MetadataBlock(_) => {
			close_run(frames);
			frames.push(Frame::Blocks(Blocks::Source(String::new())));
		}
		Tag::List(number) => {
			close_run(frames);
			frames.push(Frame::Blocks(Blocks::List {
				ordered: number.is_some(),
				items: Vec::new(),
			}));
		}
		Tag::Item => {
			close_run(frames);
			frames.push(Frame::Blocks(Blocks::Item {
				blocks: Vec::new(),
				task: None,
			}));
		}
		Tag::FootnoteDefinition(_) | Tag::DefinitionList => {
			close_run(frames);
			frames.push(Frame::Blocks(Blocks::Passthrough(Vec::new())));
		}
		Tag::DefinitionListTitle | Tag::DefinitionListDefinition => {
			close_run(frames);
			frames.push(Frame::Run(Run::of(InlineKind::Paragraph)));
		}
		Tag::Table(_) => {
			close_run(frames);
			frames.push(Frame::Blocks(Blocks::Table {
				header: Vec::new(),
				rows: Vec::new(),
				row: Vec::new(),
			}));
		}
		// The head and the rows hold nothing of their own; the cells carry it.
		Tag::TableHead | Tag::TableRow => {}
		Tag::TableCell => {
			close_run(frames);
			frames.push(Frame::Run(Run::of(InlineKind::Cell)));
		}
		Tag::Emphasis => {
			open_run(frames);
			frames.push(Frame::Run(Run::of(InlineKind::Emphasis)));
		}
		Tag::Strong => {
			open_run(frames);
			frames.push(Frame::Run(Run::of(InlineKind::Strong)));
		}
		Tag::Strikethrough => {
			open_run(frames);
			frames.push(Frame::Run(Run::of(InlineKind::StrikeThrough)));
		}
		Tag::Superscript | Tag::Subscript => {
			open_run(frames);
			frames.push(Frame::Run(Run::of(InlineKind::Passthrough)));
		}
		// An image is a link whose text is its alt text, which is what the run
		// between the tags holds already, so both close the same way.
		Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
			open_run(frames);
			frames.push(Frame::Run(Run::of(InlineKind::Link {
				url: dest_url.to_string(),
			})));
		}
	}
}

fn ended(frames: &mut Vec<Frame>, end: TagEnd) {
	match end {
		TagEnd::Paragraph
		| TagEnd::Heading(_)
		| TagEnd::TableCell
		| TagEnd::Emphasis
		| TagEnd::Strong
		| TagEnd::Strikethrough
		| TagEnd::Superscript
		| TagEnd::Subscript
		| TagEnd::Link
		| TagEnd::Image
		| TagEnd::DefinitionListTitle
		| TagEnd::DefinitionListDefinition => close_run(frames),
		TagEnd::BlockQuote(_) => {
			close_run(frames);
			if let Some(Frame::Blocks(Blocks::Quote { blocks, .. })) = frames.pop() {
				push_block(frames, Block::Quote(blocks));
			}
		}
		TagEnd::CodeBlock => {
			close_run(frames);
			if let Some(Frame::Code { lang, mut text }) = frames.pop() {
				// The parser ends the code with a newline the block does not keep.
				if text.ends_with('\n') {
					text.pop();
				}
				push_block(frames, Block::Code { lang, text });
			}
		}
		TagEnd::HtmlBlock | TagEnd::MetadataBlock(_) => {
			close_run(frames);
			if let Some(Frame::Blocks(Blocks::Source(source))) = frames.pop() {
				push_block(frames, Block::Paragraph(vec![Inline::Text(source)]));
			}
		}
		TagEnd::Item => {
			close_run(frames);
			if let Some(Frame::Blocks(Blocks::Item { blocks, .. })) = frames.pop()
				&& let Some(Frame::Blocks(Blocks::List { items, .. })) = frames.last_mut()
			{
				items.push(blocks);
			}
		}
		TagEnd::List(_) => {
			close_run(frames);
			if let Some(Frame::Blocks(Blocks::List { ordered, items })) = frames.pop() {
				push_block(frames, Block::List { ordered, items });
			}
		}
		TagEnd::FootnoteDefinition | TagEnd::DefinitionList => {
			close_run(frames);
			if let Some(Frame::Blocks(Blocks::Passthrough(blocks))) = frames.pop() {
				for block in blocks {
					push_block(frames, block);
				}
			}
		}
		TagEnd::Table => {
			close_run(frames);
			if let Some(Frame::Blocks(Blocks::Table { header, rows, .. })) = frames.pop() {
				push_block(frames, Block::Table { header, rows });
			}
		}
		TagEnd::TableHead => {
			if let Some(Frame::Blocks(Blocks::Table { header, row, .. })) = frames.last_mut() {
				*header = std::mem::take(row);
			}
		}
		TagEnd::TableRow => {
			if let Some(Frame::Blocks(Blocks::Table { rows, row, .. })) = frames.last_mut() {
				rows.push(std::mem::take(row));
			}
		}
	}
}

/// A run open on top, so an inline tag has something to sit in. A tight list
/// item's text arrives with no paragraph tags around it, and the item is
/// proper blocks all the same.
fn open_run(frames: &mut Vec<Frame>) {
	if let Some(Frame::Blocks(_)) = frames.last() {
		frames.push(Frame::Run(Run::of(InlineKind::Paragraph)));
	}
}

/// One inline into the run on top.
fn push_inline(frames: &mut Vec<Frame>, inline: Inline) {
	open_run(frames);
	if let Some(Frame::Run(run)) = frames.last_mut() {
		run.text.push(inline);
	}
}

/// The inline run on top, closed into the frame under it. A paragraph with
/// nothing in it goes nowhere: there is nothing in it to keep.
fn close_run(frames: &mut Vec<Frame>) {
	if !matches!(frames.last(), Some(Frame::Run(_))) {
		return;
	}
	let Some(Frame::Run(run)) = frames.pop() else {
		return;
	};
	let Run { kind, text } = run;
	match kind {
		InlineKind::Paragraph => {
			if !text.is_empty()
				&& let Some(Frame::Blocks(parent)) = frames.last_mut()
			{
				push_paragraph_into(parent, text);
			}
		}
		InlineKind::Heading(level) => push_block(frames, Block::Heading { level, text }),
		InlineKind::Cell => {
			if let Some(Frame::Blocks(Blocks::Table { row, .. })) = frames.last_mut() {
				row.push(text);
			}
		}
		InlineKind::Strong => push_inline(frames, Inline::Strong(text)),
		InlineKind::Emphasis => push_inline(frames, Inline::Emphasis(text)),
		InlineKind::StrikeThrough => push_inline(frames, Inline::StrikeThrough(text)),
		InlineKind::Link { url } => push_inline(frames, Inline::Link { text, url }),
		InlineKind::Passthrough => {
			for inline in text {
				push_inline(frames, inline);
			}
		}
	}
}

/// One block into the frame on top.
fn push_block(frames: &mut [Frame], block: Block) {
	if let Some(Frame::Blocks(parent)) = frames.last_mut() {
		push_block_into(parent, block);
	}
}

fn push_block_into(parent: &mut Blocks, block: Block) {
	match parent {
		Blocks::Doc(blocks) | Blocks::Quote { blocks, .. } | Blocks::Passthrough(blocks) => {
			blocks.push(block)
		}
		Blocks::Item { blocks, .. } => blocks.push(block),
		// A list fills with items and a table with rows at their end events,
		// so a block arriving here has no place it is kept.
		Blocks::List { .. } | Blocks::Table { .. } | Blocks::Source(_) => {}
	}
}

/// A run of inline text closed as a paragraph into the blocks under it. A
/// task box or an alert word rides in front, so the marker the parser ate on
/// the line before stands at the start of the first paragraph it opens.
fn push_paragraph_into(parent: &mut Blocks, mut text: Vec<Inline>) {
	match parent {
		Blocks::Item {
			task: Some(checked),
			blocks,
		} if blocks.is_empty() => {
			let mark = if *checked { "☑ " } else { "☐ " };
			text.insert(0, Inline::Text(mark.to_owned()));
		}
		Blocks::Quote {
			blocks,
			alert: Some(alert),
		} if blocks.is_empty() => {
			let word = format!("{}: ", alert_word(*alert));
			text.insert(0, Inline::Text(word));
		}
		_ => {}
	}
	push_block_into(parent, Block::Paragraph(text));
}

/// The word an alert quote opens with, as GitHub writes it.
fn alert_word(alert: BlockQuoteKind) -> &'static str {
	match alert {
		BlockQuoteKind::Note => "Note",
		BlockQuoteKind::Tip => "Tip",
		BlockQuoteKind::Important => "Important",
		BlockQuoteKind::Warning => "Warning",
		BlockQuoteKind::Caution => "Caution",
	}
}

/// The frames, closed out into the document. The parser hands back balanced
/// tags, so every frame is closed by its own end event; anything still open
/// here is a stray from text cut off mid-tag, and closes where it stands
/// with what it has read so far.
fn finished(mut frames: Vec<Frame>) -> Doc {
	while frames.len() > 1 {
		match frames.pop() {
			Some(Frame::Run(run)) => {
				if !run.text.is_empty()
					&& let Some(Frame::Blocks(parent)) = frames.last_mut()
				{
					push_paragraph_into(parent, run.text);
				}
			}
			Some(Frame::Code { lang, mut text }) => {
				if text.ends_with('\n') {
					text.pop();
				}
				if let Some(Frame::Blocks(parent)) = frames.last_mut() {
					push_block_into(parent, Block::Code { lang, text });
				}
			}
			Some(Frame::Blocks(blocks)) => {
				if let Some(Frame::Blocks(parent)) = frames.last_mut() {
					match blocks {
						Blocks::Quote { blocks, .. } | Blocks::Passthrough(blocks) => {
							for block in blocks {
								push_block_into(parent, block);
							}
						}
						Blocks::Item { blocks, .. } => {
							for block in blocks {
								push_block_into(parent, block);
							}
						}
						Blocks::Doc(blocks) => {
							for block in blocks {
								push_block_into(parent, block);
							}
						}
						Blocks::List { ordered, items } => {
							push_block_into(parent, Block::List { ordered, items });
						}
						Blocks::Table { header, rows, .. } => {
							push_block_into(parent, Block::Table { header, rows });
						}
						Blocks::Source(source) => {
							push_paragraph_into(parent, vec![Inline::Text(source)]);
						}
					}
				}
			}
			None => break,
		}
	}
	let Some(Frame::Blocks(Blocks::Doc(blocks))) = frames.pop() else {
		return Doc::default();
	};
	Doc { blocks }
}

#[cfg(test)]
mod tests {
	use super::*;

	fn text(s: &str) -> Inline {
		Inline::Text(s.to_owned())
	}

	fn paragraph(inlines: Vec<Inline>) -> Block {
		Block::Paragraph(inlines)
	}

	fn heading(level: u8, s: &str) -> Block {
		Block::Heading {
			level,
			text: vec![text(s)],
		}
	}

	#[test]
	fn an_empty_string_reads_as_an_empty_text() {
		assert_eq!(read(""), Doc::default());
	}

	#[test]
	fn whitespace_only_reads_as_an_empty_text() {
		assert_eq!(read("  \n\t\n  "), Doc::default());
	}

	#[test]
	fn a_plain_paragraph_holds_its_text() {
		assert_eq!(
			read("hello there"),
			Doc {
				blocks: vec![paragraph(vec![text("hello there")])],
			}
		);
	}

	#[test]
	fn soft_and_hard_breaks_become_breaks() {
		assert_eq!(
			read("one\ntwo\n\nthree  \nway\nfour\\"),
			Doc {
				blocks: vec![
					paragraph(vec![text("one"), Inline::Break, text("two")]),
					paragraph(vec![
						text("three"),
						Inline::Break,
						text("way"),
						Inline::Break,
						text("four\\"),
					]),
				],
			}
		);
	}

	#[test]
	fn the_six_heading_levels_come_through_in_order() {
		assert_eq!(
			read("# one\n## two\n### three\n#### four\n##### five\n###### six"),
			Doc {
				blocks: vec![
					heading(1, "one"),
					heading(2, "two"),
					heading(3, "three"),
					heading(4, "four"),
					heading(5, "five"),
					heading(6, "six"),
				],
			}
		);
	}

	#[test]
	fn a_line_of_seven_hashes_is_not_a_heading() {
		// Seven hashes open nothing: the parser reads the line as the text it
		// is, so there is no level above six to clamp here.
		assert_eq!(
			read("####### seven"),
			Doc {
				blocks: vec![paragraph(vec![text("####### seven")])],
			}
		);
	}

	#[test]
	fn a_fenced_block_keeps_its_language() {
		assert_eq!(
			read("```rust\nlet a = 1;\nlet b = 2;\n```"),
			Doc {
				blocks: vec![Block::Code {
					lang: "rust".to_owned(),
					text: "let a = 1;\nlet b = 2;".to_owned(),
				}],
			}
		);
	}

	#[test]
	fn a_fenced_block_without_a_language_has_an_empty_one() {
		assert_eq!(
			read("```\njust code\n```"),
			Doc {
				blocks: vec![Block::Code {
					lang: String::new(),
					text: "just code".to_owned(),
				}],
			}
		);
	}

	#[test]
	fn an_indented_block_is_code_without_a_language() {
		assert_eq!(
			read("    indented line\n    second line\n"),
			Doc {
				blocks: vec![Block::Code {
					lang: String::new(),
					text: "indented line\nsecond line".to_owned(),
				}],
			}
		);
	}

	#[test]
	fn an_unordered_list_holds_one_block_per_item() {
		assert_eq!(
			read("- a\n- b\n"),
			Doc {
				blocks: vec![Block::List {
					ordered: false,
					items: vec![
						vec![paragraph(vec![text("a")])],
						vec![paragraph(vec![text("b")])],
					],
				}],
			}
		);
	}

	#[test]
	fn an_ordered_list_is_ordered_when_it_has_a_start_number() {
		assert_eq!(
			read("3. three\n4. four\n"),
			Doc {
				blocks: vec![Block::List {
					ordered: true,
					items: vec![
						vec![paragraph(vec![text("three")])],
						vec![paragraph(vec![text("four")])],
					],
				}],
			}
		);
	}

	#[test]
	fn a_list_nested_in_an_item_is_one_of_its_blocks() {
		assert_eq!(
			read("- outer\n  - inner\n"),
			Doc {
				blocks: vec![Block::List {
					ordered: false,
					items: vec![vec![
						paragraph(vec![text("outer")]),
						Block::List {
							ordered: false,
							items: vec![vec![paragraph(vec![text("inner")])]],
						},
					]],
				}],
			}
		);
	}

	#[test]
	fn a_tight_list_wraps_its_text_in_paragraphs() {
		assert_eq!(
			read("- first\n  continued\n- second\n"),
			Doc {
				blocks: vec![Block::List {
					ordered: false,
					items: vec![
						vec![paragraph(vec![
							text("first"),
							Inline::Break,
							text("continued")
						])],
						vec![paragraph(vec![text("second")])],
					],
				}],
			}
		);
	}

	#[test]
	fn a_task_list_marks_both_boxes_in_its_first_paragraph() {
		assert_eq!(
			read("- [ ] to do\n- [x] done\n"),
			Doc {
				blocks: vec![Block::List {
					ordered: false,
					items: vec![
						vec![paragraph(vec![text("☐ "), text("to do")])],
						vec![paragraph(vec![text("☑ "), text("done")])],
					],
				}],
			}
		);
	}

	#[test]
	fn a_quote_holds_blocks_of_its_own() {
		assert_eq!(
			read("> quoted line\n> and more\n"),
			Doc {
				blocks: vec![Block::Quote(vec![paragraph(vec![
					text("quoted line"),
					Inline::Break,
					text("and more"),
				])])],
			}
		);
	}

	#[test]
	fn an_alert_quote_opens_with_its_word() {
		assert_eq!(
			read("> [!NOTE]\n> note body\n"),
			Doc {
				blocks: vec![Block::Quote(vec![paragraph(vec![
					text("Note: "),
					text("note body"),
				])])],
			}
		);
	}

	#[test]
	fn a_thematic_break_is_a_rule() {
		assert_eq!(
			read("above\n\n---\n\nbelow\n"),
			Doc {
				blocks: vec![
					paragraph(vec![text("above")]),
					Block::Rule,
					paragraph(vec![text("below")]),
				],
			}
		);
	}

	#[test]
	fn a_table_holds_a_header_and_two_rows() {
		assert_eq!(
			read("| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n"),
			Doc {
				blocks: vec![Block::Table {
					header: vec![vec![text("a")], vec![text("b")]],
					rows: vec![
						vec![vec![text("1")], vec![text("2")]],
						vec![vec![text("3")], vec![text("4")]],
					],
				}],
			}
		);
	}

	#[test]
	fn a_row_shorter_than_the_header_keeps_the_cells_it_has() {
		// The parser pads a short row out to the width of the header with an
		// empty run, and the row keeps the table's shape all the same.
		assert_eq!(
			read("| a | b |\n| --- | --- |\n| only |\n"),
			Doc {
				blocks: vec![Block::Table {
					header: vec![vec![text("a")], vec![text("b")]],
					rows: vec![vec![vec![text("only")], vec![]]],
				}],
			}
		);
	}

	#[test]
	fn bold_italic_strike_code_link_and_image_all_read() {
		assert_eq!(
			read(
				"**bold** *italic* ~~gone~~ `code` [site](https://example.com) ![alt](https://example.com/i.png)"
			),
			Doc {
				blocks: vec![paragraph(vec![
					Inline::Strong(vec![text("bold")]),
					text(" "),
					Inline::Emphasis(vec![text("italic")]),
					text(" "),
					Inline::StrikeThrough(vec![text("gone")]),
					text(" "),
					Inline::Code("code".to_owned()),
					text(" "),
					Inline::Link {
						text: vec![text("site")],
						url: "https://example.com".to_owned(),
					},
					text(" "),
					Inline::Link {
						text: vec![text("alt")],
						url: "https://example.com/i.png".to_owned(),
					},
				])],
			}
		);
	}

	#[test]
	fn an_inline_tag_stays_the_text_it_was() {
		assert_eq!(
			read("a <b>bold</b> word"),
			Doc {
				blocks: vec![paragraph(vec![
					text("a "),
					text("<b>"),
					text("bold"),
					text("</b>"),
					text(" word"),
				])],
			}
		);
	}

	#[test]
	fn a_block_of_html_stays_text_in_a_paragraph() {
		assert_eq!(
			read("<div>\nraw lines\n</div>\n"),
			Doc {
				blocks: vec![paragraph(vec![text("<div>\nraw lines\n</div>\n")])],
			}
		);
	}

	#[test]
	fn an_unfinished_fence_gives_the_code_it_has() {
		assert_eq!(
			read("```rust\nlet a = 1;\n"),
			Doc {
				blocks: vec![Block::Code {
					lang: "rust".to_owned(),
					text: "let a = 1;".to_owned(),
				}],
			}
		);
	}

	#[test]
	fn windows_line_endings_read_like_any_other() {
		assert_eq!(
			read("one\r\ntwo\r\n\r\nthree\r\n"),
			Doc {
				blocks: vec![
					paragraph(vec![text("one"), Inline::Break, text("two")]),
					paragraph(vec![text("three")]),
				],
			}
		);
	}
}
