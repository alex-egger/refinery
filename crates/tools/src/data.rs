//! `csv_profile`: what is in a workspace CSV or TSV, before anything queries it.

use std::collections::HashMap;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::workspace::{display_relative, resolve_workspace_path};

const DEFAULT_MAX_ROWS: usize = 200_000;
const MAX_ROWS: usize = 1_000_000;
const MAX_COLUMNS: usize = 512;
/// Distinct values remembered for one column. Past it the column is only counted.
const DISTINCT_CAP: usize = 1_000;
const TOP_VALUES: usize = 3;
/// How much of the file decides the delimiter when none is given.
const SNIFF_BYTES: usize = 64 * 1024;
const SNIFF_LINES: usize = 200;
const DEFAULT_MAX_CHARS: usize = 24_000;
const MAX_CHARS: usize = 60_000;
/// Room left for the lines under the table.
const TRAILER_RESERVE: usize = 200;

const CANDIDATES: [char; 4] = [',', '\t', ';', '|'];
/// Read as missing when a cell holds nothing but one of these, in any case.
pub(super) const NULL_WORDS: [&str; 5] = ["na", "n/a", "null", "nan", "none"];

#[derive(Debug, Clone, Deserialize)]
pub struct CsvProfileArgs {
	pub file: String,
	/// `,`, `tab`, `;` or `|`. Sniffed from the file when omitted.
	#[serde(default)]
	pub delimiter: Option<String>,
	#[serde(default)]
	pub max_rows: Option<usize>,
	#[serde(default)]
	pub max_chars: Option<usize>,
}

pub struct CsvProfile;

impl Tool for CsvProfile {
	const NAME: &'static str = "csv_profile";
	type Error = ToolExecutionError;
	type Args = CsvProfileArgs;
	type Output = String;

	fn description(&self) -> String {
		"Profile a workspace CSV or TSV: rows, delimiter, and per column the type, nulls, distinct count, range, mean and top values."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["file"],"properties":{
			"file":{"type":"string","description":"Workspace-relative CSV or TSV path (8 MiB at most)"},
			"delimiter":{"type":"string","enum":[",","tab",";","|"],"description":"Sniffed when omitted"},
			"max_rows":{"type":"integer","description":"Rows to profile (default 200000, max 1000000)"},
			"max_chars":{"type":"integer","description":"Output cap (default 24000, max 60000)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		csv_profile_exec(args).await
	}
}

pub(super) async fn csv_profile_exec(
	args: CsvProfileArgs,
) -> Result<String, ToolExecutionError> {
	let path = resolve_workspace_path(&args.file)?;
	if !path.is_file() {
		return Err(ToolExecutionError::other(format!(
			"'{}' is not a file",
			display_relative(&path)
		)));
	}
	let text =
		super::workspace::read_bounded_utf8(&path, super::workspace::MAX_TOOL_FILE_BYTES)?;
	let delimiter = match &args.delimiter {
		Some(raw) => delimiter_from(raw)?,
		None => sniff_delimiter(&text),
	};
	let max_rows = args.max_rows.unwrap_or(DEFAULT_MAX_ROWS).clamp(1, MAX_ROWS);
	let max_chars = args
		.max_chars
		.unwrap_or(DEFAULT_MAX_CHARS)
		.clamp(1, MAX_CHARS);
	let profile = profile_csv(&text, delimiter, max_rows)?;
	Ok(render(&profile, &display_relative(&path), max_chars))
}

pub(super) fn delimiter_from(arg: &str) -> Result<char, ToolExecutionError> {
	match arg.trim().to_ascii_lowercase().as_str() {
		"," | "comma" => Ok(','),
		"tab" | "\\t" => Ok('\t'),
		";" | "semicolon" => Ok(';'),
		"|" | "pipe" => Ok('|'),
		_ => Err(ToolExecutionError::other(
			"delimiter must be `,`, `tab`, `;` or `|`",
		)),
	}
}

/// One column's running statistics over the rows profiled so far.
struct Column {
	name: String,
	nulls: usize,
	filled: usize,
	integers: usize,
	floats: usize,
	booleans: usize,
	other: usize,
	int_sum: i128,
	int_min: Option<i64>,
	int_max: Option<i64>,
	float_min: Option<f64>,
	float_max: Option<f64>,
	float_sum: f64,
	text_min: Option<String>,
	text_max: Option<String>,
	values: HashMap<String, u64>,
	/// More distinct values than [`DISTINCT_CAP`]: the map is no longer complete.
	overflow: bool,
}

impl Column {
	fn new(name: String) -> Self {
		Self {
			name,
			nulls: 0,
			filled: 0,
			integers: 0,
			floats: 0,
			booleans: 0,
			other: 0,
			int_sum: 0,
			int_min: None,
			int_max: None,
			float_min: None,
			float_max: None,
			float_sum: 0.0,
			text_min: None,
			text_max: None,
			values: HashMap::new(),
			overflow: false,
		}
	}

	fn observe(&mut self, raw: &str) {
		let value = raw.trim();
		if value.is_empty()
			|| (value.len() <= 5 && NULL_WORDS.contains(&value.to_ascii_lowercase().as_str()))
		{
			self.nulls += 1;
			return;
		}
		self.filled += 1;
		if !self.overflow {
			*self.values.entry(value.to_string()).or_insert(0) += 1;
			if self.values.len() > DISTINCT_CAP {
				self.overflow = true;
				self.values.clear();
			}
		}
		match value.parse::<i64>() {
			Ok(int) => {
				self.integers += 1;
				self.int_sum += i128::from(int);
				self.int_min = Some(self.int_min.map_or(int, |m| m.min(int)));
				self.int_max = Some(self.int_max.map_or(int, |m| m.max(int)));
			}
			Err(_)
				if value.eq_ignore_ascii_case("true")
					|| value.eq_ignore_ascii_case("false") =>
			{
				self.booleans += 1;
			}
			Err(_) => match value.parse::<f64>() {
				Ok(float) if float.is_finite() => {
					self.floats += 1;
					self.float_sum += float;
					self.float_min = Some(self.float_min.map_or(float, |m| m.min(float)));
					self.float_max = Some(self.float_max.map_or(float, |m| m.max(float)));
				}
				_ => self.other += 1,
			},
		}
		if self.text_min.as_deref().is_none_or(|m| value < m) {
			self.text_min = Some(value.to_string());
		}
		if self.text_max.as_deref().is_none_or(|m| value > m) {
			self.text_max = Some(value.to_string());
		}
	}

	fn kind(&self) -> &'static str {
		if self.filled == 0 {
			"empty"
		} else if self.other > 0 {
			"text"
		} else if self.booleans > 0 {
			if self.integers + self.floats == 0 {
				"boolean"
			} else {
				"text"
			}
		} else if self.floats > 0 {
			"float"
		} else {
			"integer"
		}
	}
}

pub(super) struct Profile {
	delimiter: char,
	rows: usize,
	rows_profiled: usize,
	ragged: usize,
	columns: Vec<Column>,
}

/// Profile `text` as CSV with `delimiter`. The first row is the header. Past `max_rows` the rows
/// are only counted.
pub(super) fn profile_csv(
	text: &str,
	delimiter: char,
	max_rows: usize,
) -> Result<Profile, ToolExecutionError> {
	let mut reader = csv::ReaderBuilder::new()
		.has_headers(false)
		.flexible(true)
		.delimiter(delimiter as u8)
		.from_reader(text.as_bytes());
	let mut columns: Vec<Column> = Vec::new();
	let mut rows = 0usize;
	let mut rows_profiled = 0usize;
	let mut ragged = 0usize;
	for (index, record) in reader.records().enumerate() {
		let record = record.map_err(|error| {
			ToolExecutionError::other(format!("malformed CSV at row {}: {error}", index + 1))
		})?;
		if index == 0 {
			let width = record.len();
			if width == 0 || width > MAX_COLUMNS {
				return Err(ToolExecutionError::other(format!(
					"a header of {width} column(s); `csv_profile` reads 1..={MAX_COLUMNS}"
				)));
			}
			columns = header_names(&record).into_iter().map(Column::new).collect();
			continue;
		}
		rows += 1;
		if record.len() != columns.len() {
			ragged += 1;
		}
		if rows_profiled >= max_rows {
			continue;
		}
		rows_profiled += 1;
		for (column, cell) in columns.iter_mut().zip(record.iter()) {
			column.observe(cell);
		}
	}
	if columns.is_empty() {
		return Err(ToolExecutionError::other(
			"the file is empty; there is nothing to profile",
		));
	}
	Ok(Profile {
		delimiter,
		rows,
		rows_profiled,
		ragged,
		columns,
	})
}

/// Header cells as column names: trimmed, a byte order mark dropped from the first, an empty
/// cell named by its position, and a repeated name told apart by a number.
pub(super) fn header_names(record: &csv::StringRecord) -> Vec<String> {
	let mut names: Vec<String> = Vec::with_capacity(record.len());
	for (index, cell) in record.iter().enumerate() {
		let cell = cell.trim().trim_start_matches('\u{feff}').trim();
		let base = if cell.is_empty() {
			format!("col_{}", index + 1)
		} else {
			cell.chars().take(48).collect()
		};
		let mut name = base.clone();
		let mut suffix = 2;
		while names.contains(&name) {
			name = format!("{base}_{suffix}");
			suffix += 1;
		}
		names.push(name);
	}
	names
}

/// The delimiter that splits the first lines of the file the same way every time; failing
/// that, the one that splits the most of them.
pub(super) fn sniff_delimiter(text: &str) -> char {
	let sample: Vec<&str> = text
		.get(..SNIFF_BYTES.min(text.len()))
		.unwrap_or(text)
		.lines()
		.filter(|line| !line.trim().is_empty())
		.take(SNIFF_LINES)
		.collect();
	let mut best = ',';
	let mut best_score = (0usize, 0usize, 0usize);
	for candidate in CANDIDATES {
		let counts: Vec<usize> = sample
			.iter()
			.map(|line| count_unquoted(line, candidate))
			.collect();
		let split_lines = counts.iter().filter(|count| **count > 0).count();
		let consistent = usize::from(
			split_lines == sample.len() && counts.windows(2).all(|pair| pair[0] == pair[1]),
		);
		// Two candidates that both split every line: the one that splits it finer is the delimiter,
		// and the other sits inside its cells.
		let score = (consistent, split_lines, counts.iter().sum());
		if score > best_score {
			best_score = score;
			best = candidate;
		}
	}
	best
}

/// How often `delimiter` occurs in `line` outside double quotes.
fn count_unquoted(line: &str, delimiter: char) -> usize {
	let mut quoted = false;
	let mut count = 0;
	for ch in line.chars() {
		match ch {
			'"' => quoted = !quoted,
			_ if ch == delimiter && !quoted => count += 1,
			_ => {}
		}
	}
	count
}

/// `text` cut to `width` characters, the last one an ellipsis when something was cut.
fn fit(text: &str, width: usize) -> String {
	if text.chars().count() <= width {
		return text.to_string();
	}
	let mut cut: String = text.chars().take(width.saturating_sub(1)).collect();
	cut.push('…');
	cut
}

/// A float with no more digits than it needs.
fn number(value: f64) -> String {
	let text = format!("{value:.4}");
	let trimmed = text.trim_end_matches('0').trim_end_matches('.');
	if trimmed.is_empty() || trimmed == "-0" {
		"0".to_string()
	} else {
		trimmed.to_string()
	}
}

/// The smallest value, the largest, and the mean where there is one.
fn range(column: &Column) -> (String, String, String) {
	match column.kind() {
		"integer" => (
			column.int_min.map(|v| v.to_string()).unwrap_or_default(),
			column.int_max.map(|v| v.to_string()).unwrap_or_default(),
			number(column.int_sum as f64 / column.integers as f64),
		),
		"float" => (
			column
				.int_min
				.map(|v| v as f64)
				.into_iter()
				.chain(column.float_min)
				.reduce(f64::min)
				.map(number)
				.unwrap_or_default(),
			column
				.int_max
				.map(|v| v as f64)
				.into_iter()
				.chain(column.float_max)
				.reduce(f64::max)
				.map(number)
				.unwrap_or_default(),
			number(
				(column.int_sum as f64 + column.float_sum)
					/ (column.integers + column.floats) as f64,
			),
		),
		_ => (
			column
				.text_min
				.as_deref()
				.map(|v| fit(v, 12))
				.unwrap_or_default(),
			column
				.text_max
				.as_deref()
				.map(|v| fit(v, 12))
				.unwrap_or_default(),
			String::new(),
		),
	}
}

/// The most frequent values with their counts, where counting them meant something.
fn top_values(column: &Column) -> String {
	if column.overflow || matches!(column.kind(), "float" | "empty") {
		return String::new();
	}
	let mut entries: Vec<(&String, &u64)> = column.values.iter().collect();
	entries.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
	entries
		.iter()
		.take(TOP_VALUES)
		.map(|(value, count)| format!("{}={}", fit(value, 24), count))
		.collect::<Vec<_>>()
		.join(" ")
}

fn render(profile: &Profile, file: &str, max_chars: usize) -> String {
	let mut out = format!(
		"csv_profile: file={file} rows={} columns={} delimiter='{}' ragged_rows={} profiled_rows={}\n",
		profile.rows,
		profile.columns.len(),
		profile.delimiter.to_string().replace('\t', "tab"),
		profile.ragged,
		profile.rows_profiled
	);
	out.push_str(&format!(
		"{:<4} {:<16} {:<8} {:>6} {:>9}  {:<12} {:<12} {:<10} {}\n",
		"#", "name", "type", "nulls", "distinct", "min", "max", "mean", "top values"
	));
	let limit = max_chars
		.saturating_sub(TRAILER_RESERVE)
		.max(out.chars().count());
	let lines: Vec<String> = profile
		.columns
		.iter()
		.enumerate()
		.map(|(index, column)| {
			let (min, max, mean) = range(column);
			format!(
				"{:<4} {:<16} {:<8} {:>6} {:>9}  {:<12} {:<12} {:<10} {}",
				index + 1,
				fit(&column.name, 16),
				column.kind(),
				column.nulls,
				if column.overflow {
					format!(">{}", DISTINCT_CAP)
				} else {
					column.values.len().to_string()
				},
				min,
				max,
				mean,
				top_values(column)
			)
		})
		.collect();
	let mut shown = 0;
	for line in &lines {
		if out.chars().count() + line.chars().count() + 1 > limit {
			break;
		}
		out.push_str(line);
		out.push('\n');
		shown += 1;
	}
	if shown < lines.len() {
		let names: Vec<&str> = profile.columns[shown..]
			.iter()
			.take(12)
			.map(|column| column.name.as_str())
			.collect();
		out.push_str(&format!(
			"[... {} more column(s), first 12 by number: {}]\n",
			lines.len() - shown,
			names.join(", ")
		));
	}
	if profile.ragged > 0 {
		out.push_str("a row with another number of fields than the header is counted as ragged; only the fields that line up were profiled\n");
	}
	if profile.rows > profile.rows_profiled {
		out.push_str(&format!(
			"the statistics cover the first {} of {} rows\n",
			profile.rows_profiled, profile.rows
		));
	}
	out.push_str("the first row is the header; an empty cell, or na, n/a, null, nan or none in any case, is a null\n");
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	fn rows(text: &str, delimiter: char) -> Profile {
		profile_csv(text, delimiter, 1_000).expect("profile parses")
	}

	#[test]
	fn mixed_columns_get_types_nulls_ranges_and_top_values() {
		let text = "region,units,price,paid,\"note, with comma\"\nnorth,10,2.5,true,hello\nsouth,,3,true,\"quoted, cell\"\nnorth,5,1.25,false,hi\n\"east, west\",0,-2.0,N/A,bye\n";
		let profile = rows(text, ',');
		assert_eq!((profile.rows, profile.ragged), (4, 0));
		let kinds: Vec<&str> = profile.columns.iter().map(Column::kind).collect();
		assert_eq!(kinds, ["text", "integer", "float", "boolean", "text"]);
		let units = &profile.columns[1];
		assert_eq!(units.nulls, 1);
		assert_eq!((units.int_min, units.int_max), (Some(0), Some(10)));
		let price = &profile.columns[2];
		assert_eq!(price.nulls, 0);
		assert_eq!(range(price), ("-2".into(), "3".into(), "1.1875".into()));
		assert_eq!(price.values.len(), 4);
		// A quoted comma is part of the cell, not a separator.
		assert_eq!(profile.columns[4].name, "note, with comma");
		assert_eq!(profile.columns[4].values["quoted, cell"], 1);
		assert_eq!(
			top_values(&profile.columns[0]),
			"north=2 east, west=1 south=1"
		);
		assert_eq!(top_values(price), "", "a float column has no top values");
	}

	#[test]
	fn the_delimiter_is_sniffed_from_consistent_splits() {
		let tsv = "name\tnote\tunits\na\t\"x, y\"\t1\nb\tplain, with comma\t2\n";
		assert_eq!(sniff_delimiter(tsv), '\t');
		assert_eq!(sniff_delimiter("a;b;c\n1;2;3\n4;5;6\n"), ';');
		assert_eq!(sniff_delimiter("a|b|c\n1|2|3\n"), '|');
		assert_eq!(sniff_delimiter("a,b,c\n1,2,3\n"), ',');
		// Nothing splits every line the same way: the most frequent separator wins.
		assert_eq!(sniff_delimiter("a,b,c\n1,2\nx,y,z,w\n"), ',');
		// Two that split every line: the finer one is the delimiter.
		assert_eq!(sniff_delimiter("a,b\tc\td\n1,2\t3\t4\n"), '\t');
		// A comma inside quotes is not a split.
		assert_eq!(sniff_delimiter("\"a,b\",c\nd,e\n"), ',');
		assert_eq!(sniff_delimiter(""), ',');
	}

	#[test]
	fn ragged_rows_are_counted_and_only_lineup_fields_profiled() {
		let text = "id,note\n1,ok\n2\n3,\n4,a very long piece of text that is not a number\n";
		let profile = rows(text, ',');
		assert_eq!((profile.rows, profile.ragged), (4, 1));
		assert_eq!(profile.columns[1].nulls, 1);
		assert_eq!(profile.columns[1].kind(), "text");
		assert!(render(&profile, "x.csv", 24_000).contains("counted as ragged"));
	}

	#[test]
	fn headers_get_usable_names() {
		let profile = rows("\u{feff}name,,name,x\n1,2,3,4\n", ',');
		let names: Vec<&str> = profile.columns.iter().map(|c| c.name.as_str()).collect();
		assert_eq!(names, ["name", "col_2", "name_2", "x"]);
	}

	#[test]
	fn past_max_rows_rows_are_only_counted() {
		let profile = profile_csv("n\n1\n2\n3\n4\n", ',', 2).expect("profile parses");
		assert_eq!((profile.rows, profile.rows_profiled), (4, 2));
		assert_eq!(profile.columns[0].int_max, Some(2));
		let rendered = render(&profile, "n.csv", 24_000);
		assert!(rendered.starts_with(
			"csv_profile: file=n.csv rows=4 columns=1 delimiter=',' ragged_rows=0 profiled_rows=2\n"
		));
		assert!(rendered.contains("the statistics cover the first 2 of 4 rows"));
	}

	#[test]
	fn the_output_is_capped_and_names_the_columns_it_left_out() {
		let mut text = String::from("a,b,c\n");
		for i in 0..50 {
			text.push_str(&format!("{i},{},{i}\n", "word".repeat(20)));
		}
		let rendered = render(&rows(&text, ','), "wide.csv", 400);
		assert!(rendered.chars().count() < 600, "{rendered}");
		assert!(rendered.contains("more column(s), first 12 by number: a, b, c"));
	}

	#[test]
	fn empty_wide_and_malformed_inputs_are_refused() {
		assert!(profile_csv("", ',', 10).is_err());
		assert!(profile_csv("only a header\n", ',', 10).is_ok());
		let wide = vec!["x"; MAX_COLUMNS + 1].join(",");
		assert!(profile_csv(&wide, ',', 10).is_err());
		assert_eq!(delimiter_from("TAB").unwrap(), '\t');
		assert_eq!(delimiter_from(";").unwrap(), ';');
		assert!(delimiter_from("/").is_err());
	}

	#[test]
	fn distinct_values_are_capped_and_then_only_counted() {
		let mut text = String::from("id\n");
		for i in 0..(DISTINCT_CAP + 5) {
			text.push_str(&format!("v{i}\n"));
		}
		let profile = profile_csv(&text, ',', 5_000).expect("profile parses");
		assert!(profile.columns[0].overflow);
		assert_eq!(top_values(&profile.columns[0]), "");
		assert!(render(&profile, "ids.csv", 24_000).contains(&format!(">{}", DISTINCT_CAP)));
	}

	#[test]
	fn profiles_a_file_in_the_workspace_end_to_end() {
		let out = futures::executor::block_on(csv_profile_exec(CsvProfileArgs {
			file: "tests/fixtures/sales.csv".to_string(),
			delimiter: None,
			max_rows: None,
			max_chars: None,
		}))
		.expect("the fixture profiles");
		println!("{out}");
		assert!(out.starts_with(
			"csv_profile: file=tests/fixtures/sales.csv rows=4 columns=6 delimiter=',' ragged_rows=0 profiled_rows=4\n"
		));
		assert!(out.contains("integer"));
		assert!(out.contains("boolean"));
		assert!(out.contains("price error"));

		let outside = futures::executor::block_on(csv_profile_exec(CsvProfileArgs {
			file: "/etc/hosts".to_string(),
			delimiter: None,
			max_rows: None,
			max_chars: None,
		}))
		.expect_err("a path outside the workspace is refused");
		assert!(outside.to_string().len() < 400);
	}

	#[test]
	fn numbers_print_only_the_digits_they_need() {
		assert_eq!(number(241.37), "241.37");
		assert_eq!(number(100.0), "100");
		assert_eq!(number(-0.00001), "0");
		assert_eq!(number(0.5), "0.5");
	}
}
