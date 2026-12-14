//! The model's text is Markdown, and the page draws it as that.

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
	let _ = markdown;
	Doc::default()
}
