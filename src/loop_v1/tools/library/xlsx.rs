//! `xlsx_read`: a range of a sheet as a table, and the reading of a file's kind, units and
//! cells that `library_add` shares.

use std::{io::Cursor, path::Path};

use calamine::{Data, Reader, Xlsx};
use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::tools::{
	web,
	workspace::{display_relative, resolve_workspace_path},
	xml,
};
use crate::loop_v1::{
	image::zip,
	memory::{Unit, blocks},
};

#[derive(Debug, Clone, Deserialize)]
pub struct XlsxReadArgs {
	pub file: String,
	/// A sheet by its name, or by its number from 1. The first unless named.
	#[serde(default)]
	pub sheet: Option<String>,
	/// Cells such as `B2:D9`, columns such as `A:C`, rows such as `3:10`. The used range unless named.
	#[serde(default)]
	pub range: Option<String>,
	/// The most characters to return: 24000 unless asked, 60000 at most.
	#[serde(default)]
	pub max_chars: Option<usize>,
}

pub struct XlsxRead;

impl Tool for XlsxRead {
	const NAME: &'static str = "xlsx_read";
	type Error = ToolExecutionError;
	type Args = XlsxReadArgs;
	type Output = String;

	fn description(&self) -> String {
		"Read a range of a sheet of a workspace spreadsheet as a table. A date is as the sheet keeps it, in Excel's number form: day 1 is 1900-01-01."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["file"],"properties":{
			"file":{"type":"string","description":"Workspace-relative .xlsx path"},
			"sheet":{"type":"string","description":"A sheet by its name, or by its number from 1 (default the first)"},
			"range":{"type":"string","description":"Cells such as B2:D9, columns such as A:C, rows such as 3:10 (default the used range)"},
			"max_chars":{"type":"integer","description":"The most characters to return (default 24000, max 60000)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		xlsx_read_exec(&args)
	}
}

/// The most rows and columns one read returns.
const ROWS: usize = 200;
const COLUMNS: usize = 40;

/// The most rows and columns of a sheet that are kept.
const SHEET_ROWS: usize = 2_000;
const SHEET_COLUMNS: usize = 256;

/// The most characters of one cell.
const CELL: usize = 500;

/// Excel's last column.
const LAST_COLUMN: u32 = 16_384;

pub(crate) fn xlsx_read_exec(args: &XlsxReadArgs) -> Result<String, ToolExecutionError> {
	let path = checked(&args.file)?;
	let mut workbook = Xlsx::new(Cursor::new(std::fs::read(&path).map_err(|e| {
		ToolExecutionError::other(format!("cannot read '{}': {e}", display_relative(&path)))
	})?))
	.map_err(|e| {
		ToolExecutionError::other(format!("the workbook could not be opened: {e}"))
	})?;
	let names = workbook.sheet_names();
	let sheet = match args
		.sheet
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		None => 0,
		Some(word) => {
			// A name that is a number names a sheet by its number, unless one is so called.
			let named = names.iter().position(|name| name == word);
			named
				.or_else(|| word.parse::<usize>().ok()?.checked_sub(1))
				.filter(|at| *at < names.len())
				.ok_or_else(|| {
					ToolExecutionError::other(format!(
						"there is no sheet \"{word}\" in {}: {}",
						display_relative(&path),
						names.join(", ")
					))
				})?
		}
	};
	let range = workbook
		.worksheet_range_at(sheet)
		.ok_or_else(|| ToolExecutionError::other("the sheet could not be read"))?
		.map_err(|e| ToolExecutionError::other(format!("the sheet could not be read: {e}")))?;
	let (first_row, first_column) = range.start().ok_or_else(|| {
		ToolExecutionError::other(format!(
			"sheet \"{}\" is empty",
			names.get(sheet).map_or("", String::as_str)
		))
	})?;
	let (last_row, last_column) = range.end().unwrap_or((first_row, first_column));
	// The window asked for, or the used range.
	let (from, to) = match args
		.range
		.as_deref()
		.map(str::trim)
		.filter(|r| !r.is_empty())
	{
		None => ((first_row, first_column), (last_row, last_column)),
		Some(asked) => {
			// One cell alone, `B2`, is a window of one. Two corners are of one kind: cells
			// such as B2:D9, columns such as A:C, rows such as 3:10.
			let (a, b) = asked.split_once(':').unwrap_or((asked, asked));
			let (a, b) = match (place(a), place(b)) {
				(Some(a), Some(b))
					if a.0.is_some() == b.0.is_some() && a.1.is_some() == b.1.is_some() =>
				{
					(a, b)
				}
				_ => return Err(not_a_range(asked)),
			};
			(
				(a.0.unwrap_or(first_row), a.1.unwrap_or(first_column)),
				(b.0.unwrap_or(last_row), b.1.unwrap_or(last_column)),
			)
		}
	};
	if from.0 > to.0 || from.1 > to.1 {
		return Err(ToolExecutionError::other(format!(
			"{} starts after it ends",
			args.range.as_deref().unwrap_or("")
		)));
	}
	// What there is in the window, as the sheet keeps it, within what one read returns.
	let end_row = to.0.min(from.0.saturating_add(ROWS as u32 - 1));
	let end_column = to.1.min(from.1.saturating_add(COLUMNS as u32 - 1));
	let mut cells: Vec<Vec<Option<String>>> = vec![vec![None; COLUMNS]; ROWS];
	let mut has = false;
	for (row, column, data) in range.cells() {
		if (from.0 as usize..=end_row as usize).contains(&row)
			&& (from.1 as usize..=end_column as usize).contains(&column)
		{
			cells[row - from.0 as usize][column - from.1 as usize] =
				Some(cut(&cell(data), CELL));
			has = true;
		}
	}
	if !has {
		return Err(ToolExecutionError::other(format!(
			"nothing in that range of sheet \"{}\"",
			names.get(sheet).map_or("", String::as_str)
		)));
	}
	let (rows, columns) = (end_row - from.0 + 1, end_column - from.1 + 1);
	// A window of one cell is named once; a larger one by its corners.
	let window = if (rows, columns) == (1, 1) {
		named(from.0, from.1)
	} else {
		format!(
			"{}:{}",
			named(from.0, from.1),
			named(from.0 + rows - 1, from.1 + columns - 1)
		)
	};
	let used = format!(
		"{}:{}",
		named(first_row, first_column),
		named(last_row, last_column)
	);
	let mut out = format!(
		"xlsx_read: {} · sheet {} \"{}\" · {window} of {used} · {} × {} · a date is as the sheet keeps it, in Excel's number form\n",
		display_relative(&path),
		sheet + 1,
		names.get(sheet).map_or("", String::as_str),
		counted(rows as usize, "row"),
		counted(columns as usize, "column"),
	);
	let show = |row: usize| -> String {
		format!(
			"| {} |\n",
			cells[row][..columns as usize]
				.iter()
				.map(|cell| cell.as_deref().unwrap_or(""))
				.collect::<Vec<_>>()
				.join(" | ")
		)
	};
	out.push_str(&show(0));
	out.push_str(&format!("|{}|\n", vec!["---"; columns as usize].join("|")));
	for row in 1..rows as usize {
		out.push_str(&show(row));
	}
	Ok(web::truncate(out, args.max_chars.unwrap_or(24_000).clamp(1, 60_000)).0)
}

fn checked(file: &str) -> Result<std::path::PathBuf, ToolExecutionError> {
	if !file.to_ascii_lowercase().ends_with(".xlsx")
		&& !file.to_ascii_lowercase().ends_with(".xlsm")
	{
		return Err(ToolExecutionError::other("an Excel file ends in `.xlsx`"));
	}
	resolve_workspace_path(file)
}

fn not_a_range(asked: &str) -> ToolExecutionError {
	ToolExecutionError::other(format!(
		"`{asked}` is not a range: cells such as B2:D9, columns such as A:C, rows such as 3:10"
	))
}

/// A cell's place, as a spreadsheet names it: `B2` is row 2, column 2, counted from zero. A
/// letter alone is a column and a number alone a row.
fn place(word: &str) -> Option<(Option<u32>, Option<u32>)> {
	let word = word.trim();
	let letters: String = word
		.chars()
		.take_while(|c| c.is_ascii_alphabetic())
		.collect();
	let digits = &word[letters.len()..];
	if letters.is_empty() && digits.is_empty() || digits.chars().any(|c| !c.is_ascii_digit()) {
		return None;
	}
	let column = if letters.is_empty() {
		None
	} else {
		Some(column_of(&letters)?)
	};
	let row = if digits.is_empty() {
		None
	} else {
		Some(digits.parse::<u32>().ok()?.checked_sub(1)?)
	};
	Some((row, column))
}

/// `A` is 0, `Z` is 25 and `AA` is 26. Past Excel's last column there is nothing.
fn column_of(letters: &str) -> Option<u32> {
	let number = letters.chars().fold(0u32, |so_far, c| {
		so_far
			.saturating_mul(26)
			.saturating_add(c.to_ascii_uppercase() as u32 - 64)
	});
	(number > 0 && number <= LAST_COLUMN).then_some(number - 1)
}

/// The name of a cell: row 0, column 0 is `A1`.
fn named(row: u32, column: u32) -> String {
	let mut letters = Vec::new();
	let mut number = column + 1;
	while number > 0 {
		letters.push(char::from_u32(u32::from(b'A') + (number - 1) % 26).unwrap_or('A'));
		number = (number - 1) / 26;
	}
	letters.iter().rev().collect::<String>() + &(row + 1).to_string()
}

/// A cell as a person reads it.
fn cell(data: &Data) -> String {
	match data {
		Data::Empty => String::new(),
		Data::String(text) => text.trim().to_string(),
		// A whole number is written without its fraction.
		Data::Float(number) if number.fract() == 0.0 && number.abs() < 1e15 => {
			format!("{}", *number as i64)
		}
		Data::Float(number) => format!("{number}"),
		other => other.to_string(),
	}
}

/// The most the store may be asked for a file.
pub(super) fn could_not_read(error: sqlx::Error) -> ToolExecutionError {
	ToolExecutionError::other(format!("the file could not be kept: {error}"))
}

/// `1 row`, `4 rows`.
fn counted(n: usize, what: &str) -> String {
	if n == 1 {
		format!("1 {what}")
	} else {
		format!("{n} {what}s")
	}
}

/// What kind of file it is, by how its name ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
	Pdf,
	Docx,
	Pptx,
	Xlsx,
	Text,
}

impl Kind {
	pub(super) fn of(path: &Path) -> Option<Self> {
		let ends = path
			.extension()
			.and_then(|ends| ends.to_str())
			.map(str::to_ascii_lowercase);
		match ends.as_deref() {
			Some("pdf") => Some(Self::Pdf),
			Some("docx") => Some(Self::Docx),
			Some("pptx") => Some(Self::Pptx),
			Some("xlsx") | Some("xlsm") => Some(Self::Xlsx),
			Some("txt") | Some("md") | Some("markdown") => Some(Self::Text),
			_ => None,
		}
	}

	pub(super) fn name(self) -> &'static str {
		match self {
			Self::Pdf => "pdf",
			Self::Docx => "docx",
			Self::Pptx => "pptx",
			Self::Xlsx => "xlsx",
			Self::Text => "text",
		}
	}

	/// The most bytes a file of this kind may hold.
	pub(super) fn cap(self) -> u64 {
		if self == Self::Pdf { 16 << 20 } else { 8 << 20 }
	}

	pub(super) fn mime(self) -> &'static str {
		match self {
			Self::Pdf => "application/pdf",
			Self::Docx => {
				"application/vnd.openxmlformats-officedocument.wordprocessingml.document"
			}
			Self::Pptx => {
				"application/vnd.openxmlformats-officedocument.presentationml.presentation"
			}
			Self::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
			Self::Text => "text/plain",
		}
	}
}

/// A file's text in units, and what it holds, as the answer says it.
pub(super) fn units(
	kind: Kind,
	bytes: &[u8],
) -> Result<(Vec<Unit>, String), ToolExecutionError> {
	match kind {
		Kind::Pdf => {
			let pages = pdf_extract::extract_text_from_mem_by_pages(bytes).map_err(|e| {
				ToolExecutionError::other(format!("PDF extraction failed: {e}"))
			})?;
			let count = pages.len();
			Ok((
				pages
					.iter()
					.enumerate()
					.map(|(at, text)| Unit {
						label: format!("page {}", at + 1),
						text: web::normalize_text(text),
					})
					.collect(),
				format!("{count} page(s)"),
			))
		}
		Kind::Text => {
			let text = web::normalize_text(&String::from_utf8_lossy(bytes));
			let units = blocks(&text);
			let count = units.len();
			Ok((units, format!("{count} block(s)")))
		}
		Kind::Docx => {
			let document = part(bytes, "word/document.xml")?;
			let kept: Vec<String> = xml::passages(&document, "w:p", "w:t")
				.map_err(ToolExecutionError::other)?
				.into_iter()
				.filter(|line| !line.is_empty())
				.collect();
			let paragraphs = kept.len();
			let units = blocks(&kept.join("\n\n"));
			let count = units.len();
			Ok((
				units,
				format!("{paragraphs} paragraph(s) in {count} block(s)"),
			))
		}
		Kind::Pptx => {
			let slides = slides(bytes)?;
			let count = slides.len();
			Ok((
				slides
					.into_iter()
					.map(|(at, slide)| Unit {
						label: format!("slide {at}"),
						text: slide,
					})
					.collect(),
				format!("{count} slide(s)"),
			))
		}
		Kind::Xlsx => {
			let mut workbook = Xlsx::new(Cursor::new(bytes)).map_err(|e| {
				ToolExecutionError::other(format!("the workbook could not be opened: {e}"))
			})?;
			let sheets: Vec<(String, String)> = workbook
				.worksheets()
				.into_iter()
				.map(|(name, range)| (name, sheet_text(&range)))
				.collect();
			let count = sheets.len();
			Ok((
				sheets
					.into_iter()
					.enumerate()
					.map(|(at, (name, text))| Unit {
						label: format!("sheet {}", at + 1),
						text: format!("[{name}]\n{text}"),
					})
					.collect(),
				format!("{count} sheet(s), a row a line, the cells apart with tabs"),
			))
		}
	}
}

/// One file of an Office archive, read whole.
fn part(bytes: &[u8], name: &str) -> Result<String, ToolExecutionError> {
	let mut archive = Cursor::new(bytes);
	let entry = zip::directory(&mut archive)
		.map_err(ToolExecutionError::other)?
		.into_iter()
		.find(|entry| entry.name == name)
		.ok_or_else(|| {
			ToolExecutionError::other(format!(
				"the file has no {name} in it: Office did not write it, or it is not of that kind"
			))
		})?;
	let bytes =
		zip::read(&mut archive, &entry, 16 << 20).map_err(ToolExecutionError::other)?;
	String::from_utf8(bytes)
		.map_err(|_| ToolExecutionError::other(format!("{name} is not text")))
}

/// The slides of a PowerPoint, by their number, each as its lines.
fn slides(bytes: &[u8]) -> Result<Vec<(usize, String)>, ToolExecutionError> {
	let mut names: Vec<(usize, String)> = zip::directory(&mut Cursor::new(bytes))
		.map_err(ToolExecutionError::other)?
		.into_iter()
		.filter_map(|entry| {
			let number = entry
				.name
				.strip_prefix("ppt/slides/slide")?
				.strip_suffix(".xml")?;
			Some((number.parse().ok()?, entry.name))
		})
		.collect();
	names.sort();
	if names.is_empty() {
		return Err(ToolExecutionError::other(
			"the file has no slides in it: Office did not write it, or it is not a PowerPoint",
		));
	}
	names
		.into_iter()
		.map(|(number, name)| {
			let slide = part(bytes, &name)?;
			let lines = xml::passages(&slide, "a:p", "a:t")
				.map_err(ToolExecutionError::other)?
				.into_iter()
				.filter(|line| !line.is_empty())
				.collect::<Vec<_>>()
				.join("\n");
			Ok((number, lines))
		})
		.collect()
}

/// A sheet as text: a row a line, the cells apart with tabs, and nothing after the last cell.
fn sheet_text(range: &calamine::Range<Data>) -> String {
	let mut out = String::new();
	for row in range.rows().take(SHEET_ROWS) {
		let cells: Vec<String> = row
			.iter()
			.take(SHEET_COLUMNS)
			.map(|data| cut(&cell(data), CELL))
			.collect();
		let used = cells
			.iter()
			.rposition(|cell| !cell.is_empty())
			.map_or(0, |at| at + 1);
		out.push_str(&cells[..used].join("\t"));
		out.push('\n');
	}
	out
}

fn cut(text: &str, max: usize) -> String {
	let mut cut: String = text.chars().take(max).collect();
	if cut.chars().count() < text.chars().count() {
		cut.push('…');
	}
	cut
}

#[cfg(test)]
mod tests {
	use super::super::tests::{HULLS, Scratch, YARDS, in_workspace, workbook, write};
	use super::*;

	fn xlsx(file: &str) -> XlsxReadArgs {
		XlsxReadArgs {
			file: file.to_string(),
			sheet: None,
			range: None,
			max_chars: None,
		}
	}

	#[tokio::test]
	async fn a_range_of_a_sheet_is_read_as_a_table() {
		let scratch = Scratch::new("xlsx");
		write(
			&scratch,
			"tables/hulls.xlsx",
			&workbook(&[("Hulls", HULLS), ("Yards", YARDS)]),
		);
		in_workspace(&scratch, async {
			assert_eq!(
				xlsx_read_exec(&xlsx("tables/hulls.xlsx")).unwrap(),
				"xlsx_read: tables/hulls.xlsx · sheet 1 \"Hulls\" · A1:C4 of A1:C4 · 4 rows × 3 columns · a date is as the sheet keeps it, in Excel's number form\n\
				 | Hull | Cost | Note |\n\
				 |---|---|---|\n\
				 | DDG-1000 | 4400000000 | 12.5 |\n\
				 |  |  |  |\n\
				 | FFG-62 | 1.1 |  |\n"
			);
			let mut ranged = xlsx("tables/hulls.xlsx");
			ranged.sheet = Some("Yards".to_string());
			let found = xlsx_read_exec(&ranged).unwrap();
			assert!(
				found.starts_with("xlsx_read: tables/hulls.xlsx · sheet 2 \"Yards\" · A1:A2 of A1:A2 · 2 rows × 1 column · "),
				"{found}"
			);
			assert!(found.ends_with("| Yard |\n|---|\n| Bath |\n"), "{found}");
			ranged.sheet = Some("1".to_string());
			ranged.range = Some("A2:C2".to_string());
			let found = xlsx_read_exec(&ranged).unwrap();
			assert!(found.contains("A2:C2 of A1:C4 · 1 row × 3 columns"), "{found}");
			assert!(
				found.ends_with("| DDG-1000 | 4400000000 | 12.5 |\n|---|---|---|\n"),
				"{found}"
			);
			ranged.range = Some("B:B".to_string());
			let found = xlsx_read_exec(&ranged).unwrap();
			assert!(found.contains("B1:B4 of A1:C4 · 4 rows × 1 column · "), "{found}");
			assert!(found.contains("| Cost |\n|---|\n| 4400000000 |\n|  |\n| 1.1 |\n"), "{found}");
			ranged.range = Some("C2:C4".to_string());
			let found = xlsx_read_exec(&ranged).unwrap();
			assert!(found.ends_with("| 12.5 |\n|---|\n|  |\n|  |\n"), "{found}");

			for (sheet, range, wanted) in [
				(Some("Nope"), None, "there is no sheet \"Nope\" in tables/hulls.xlsx: Hulls, Yards"),
				(Some("9"), None, "there is no sheet \"9\""),
				(None, Some("Z99"), "nothing in that range of sheet \"Hulls\""),
				(None, Some("B2:x"), "`B2:x` is not a range"),
				(None, Some("C2:A1"), "C2:A1 starts after it ends"),
			] {
				let mut call = xlsx("tables/hulls.xlsx");
				call.sheet = sheet.map(str::to_string);
				call.range = range.map(str::to_string);
				let said = match xlsx_read_exec(&call) {
					Ok(found) => panic!("the call was followed: {found}"),
					Err(error) => error.to_string(),
				};
				assert!(said.contains(wanted), "{said}");
			}
			assert!(xlsx_read_exec(&xlsx("tables/none.xlsx")).is_err());
			assert!(xlsx_read_exec(&xlsx("notes.md")).is_err());
		})
		.await;
	}

	#[test]
	fn cells_are_read_as_a_person_reads_them() {
		assert_eq!(cell(&Data::String("  x y ".to_string())), "x y");
		assert_eq!(cell(&Data::Float(12.0)), "12");
		assert_eq!(cell(&Data::Float(12.5)), "12.5");
		assert_eq!(cell(&Data::Float(1e16)), "10000000000000000");
		assert_eq!(cell(&Data::Empty), "");
		assert_eq!(column_of("A"), Some(0));
		assert_eq!(column_of("C"), Some(2));
		assert_eq!(column_of("AA"), Some(26));
		assert_eq!(column_of("ZZZ"), None);
		assert_eq!(place("B2"), Some((Some(1), Some(1))));
		assert_eq!(place("A"), Some((None, Some(0))));
		assert_eq!(place("3"), Some((Some(2), None)));
		assert_eq!(place(""), None);
		assert_eq!(place("B2x"), None);
		assert_eq!(place("ZZZ1"), None);
		assert_eq!(named(0, 0), "A1");
		assert_eq!(named(1, 27), "AB2");
		assert_eq!(counted(1, "row"), "1 row");
		assert_eq!(counted(3, "column"), "3 columns");
		assert_eq!(Kind::of(Path::new("A/Budget.PDF")), Some(Kind::Pdf));
		assert_eq!(Kind::of(Path::new("a.exe")), None);
	}
}
