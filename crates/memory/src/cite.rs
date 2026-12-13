//! The citation check, with no model in it. A report's `[S12]` has to be a stored source, and a
//! passage in quotation marks has to be in a source cited where it stands.

use std::{
	collections::{BTreeSet, HashMap},
	sync::LazyLock,
};

use refinery_base::shipped_pattern;
use regex::Regex;

use super::{Source, Store, stamp_before};

/// The fewest words a quotation has, to be a passage and not a phrase in quotes.
const LEAST_WORDS: usize = 5;
/// A piece of a quotation shorter than this is not looked for.
const LEAST_PIECE: usize = 4;
/// The most sources the answer lists.
const LISTED: usize = 50;

static CITED: LazyLock<Regex> = LazyLock::new(|| {
	shipped_pattern(r#"\[(S\d+(?:\s*[,;–-]\s*S?\d+)*)\]"#, "citation marker")
});
static STRAIGHT: LazyLock<Regex> =
	LazyLock::new(|| shipped_pattern(r#""([^"\n]+)""#, "straight quotation"));
static CURVED: LazyLock<Regex> =
	LazyLock::new(|| shipped_pattern(r#"“([^”\n]+)”"#, "curved quotation"));

/// What a check found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Checked {
	/// How many citations there are, and to how many stored sources.
	pub citations: usize,
	pub sources: usize,
	/// How many passages in quotation marks were looked for.
	pub quotations: usize,
	/// A citation whose number is no stored source, with the line it is on.
	pub dangling: Vec<(usize, i64)>,
	/// A quotation that is in none of the sources it was looked for in.
	pub unverified: Vec<Unverified>,
	/// Fetched within the day, and cited nowhere in the text.
	pub uncited: Vec<Source>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unverified {
	pub line: usize,
	pub quote: String,
	/// The words that were not found.
	pub missing: String,
	/// The sources cited where it stands.
	pub here: Vec<i64>,
	/// The sources it was looked for in: those, or every source the report cites.
	pub tried: Vec<i64>,
}

impl Checked {
	pub fn is_clean(&self) -> bool {
		self.dangling.is_empty() && self.unverified.is_empty()
	}

	/// The answer as the TUI and the shell show it, a line each.
	pub fn lines(&self) -> Vec<String> {
		let mut out = vec![format!(
			"citations: {}, to {} source(s) · {} dangling · {} of {} quotations not found in a \
			 source cited with them",
			self.citations,
			self.sources,
			self.dangling.len(),
			self.unverified.len(),
			self.quotations,
		)];
		for (line, id) in &self.dangling {
			out.push(format!("  line {line}: [S{id}] is not a stored source"));
		}
		for lost in &self.unverified {
			let mut line = format!("  line {}: `{}` ", lost.line, cut(&lost.quote, 100));
			if lost.tried.is_empty() {
				line.push_str("stands with no source cited");
			} else if lost.here.is_empty() {
				line.push_str(&format!(
					"is in none of the report's sources ({}); `{}` was not found",
					cited_list(&lost.tried),
					cut(&lost.missing, 60)
				));
			} else {
				line.push_str(&format!(
					"is in none of the sources cited here ({}); `{}` was not found",
					cited_list(&lost.here),
					cut(&lost.missing, 60)
				));
			}
			out.push(line);
		}
		if !self.uncited.is_empty() {
			out.push(format!(
				"fetched within the day and cited nowhere here: {}",
				self.uncited.len()
			));
			for source in &self.uncited {
				out.push(format!("  {}", source.line()));
			}
		}
		out
	}
}

/// A citation, with the line it is on.
struct Citation {
	line: usize,
	id: i64,
}

/// A passage in quotation marks, with the sources cited in its paragraph.
struct Quotation {
	line: usize,
	text: String,
	cited: BTreeSet<i64>,
}

/// Check a report. Every `[S#]` is looked up. Every passage in quotation marks is looked for in
/// the sources cited in its paragraph, or, where that paragraph cites none, in every source the
/// report cites.
pub fn check<'a>(store: &'a Store, text: &'a str) -> refinery_base::BoxedFuture<'a, Checked> {
	std::boxed::Box::pin(check_chain(store, text))
}

async fn check_chain(store: &Store, text: &str) -> Checked {
	let (citations, quotations) = scan(text);
	let everywhere: BTreeSet<i64> = citations.iter().map(|cited| cited.id).collect();
	let mut checked = Checked {
		citations: citations.len(),
		sources: everywhere.len(),
		quotations: quotations.len(),
		..Default::default()
	};
	let mut folded: HashMap<i64, Option<String>> = HashMap::new();
	for id in &everywhere {
		let found = match store.by_id(*id).await {
			Ok(Some(stored)) => Some(fold(&joined(&stored))),
			// A file that cannot be read is not proof that the source is missing.
			_ => None,
		};
		folded.insert(*id, found);
	}
	// A number that is no source is counted as dangling, not as a source.
	checked.sources = folded.values().filter(|text| text.is_some()).count();
	let mut said: Vec<i64> = Vec::new();
	for cited in &citations {
		if folded.get(&cited.id) == Some(&None) && !said.contains(&cited.id) {
			said.push(cited.id);
			checked.dangling.push((cited.line, cited.id));
		}
	}
	for quote in &quotations {
		let candidates = if quote.cited.is_empty() {
			&everywhere
		} else {
			&quote.cited
		};
		let mut missing: Option<String> = None;
		for piece in pieces(&quote.text) {
			let found = candidates.iter().any(|id| {
				folded.get(id).is_some_and(|text| {
					text.as_deref().is_some_and(|text| text.contains(&piece))
				})
			});
			if !found && missing.is_none() {
				missing = Some(piece);
			}
		}
		if let Some(missing) = missing {
			checked.unverified.push(Unverified {
				line: quote.line,
				quote: quote.text.clone(),
				missing,
				here: quote.cited.iter().copied().collect(),
				tried: candidates.iter().copied().collect(),
			});
		}
	}
	if let Ok(lately) = store.recent_sources(LISTED).await {
		let since = stamp_before(86_400);
		checked.uncited = lately
			.into_iter()
			.filter(|source| source.fetched_at >= since && !everywhere.contains(&source.id))
			.collect();
	}
	checked
}

/// The citations of a text, and its passages in quotation marks. Code is not read.
fn scan(text: &str) -> (Vec<Citation>, Vec<Quotation>) {
	let mut citations: Vec<Citation> = Vec::new();
	let mut quotations: Vec<Quotation> = Vec::new();
	let mut paragraph: Vec<(usize, &str)> = Vec::new();
	let mut in_code = false;
	for (at, line) in text.lines().enumerate() {
		let trimmed = line.trim_start();
		if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
			take(&mut paragraph, &mut citations, &mut quotations);
			in_code = !in_code;
			continue;
		}
		if in_code || line.trim().is_empty() {
			take(&mut paragraph, &mut citations, &mut quotations);
			continue;
		}
		paragraph.push((at + 1, line));
	}
	take(&mut paragraph, &mut citations, &mut quotations);
	(citations, quotations)
}

/// Read a paragraph: the sources it cites, and what it quotes.
fn take(
	paragraph: &mut Vec<(usize, &str)>,
	citations: &mut Vec<Citation>,
	quotations: &mut Vec<Quotation>,
) {
	if paragraph.is_empty() {
		return;
	}
	let mut here: BTreeSet<i64> = BTreeSet::new();
	for (line, text) in paragraph.iter() {
		for found in CITED.captures_iter(text) {
			for id in numbers(&found[1]) {
				citations.push(Citation { line: *line, id });
				here.insert(id);
			}
		}
	}
	for (line, text) in paragraph.iter() {
		let mut passages: Vec<String> = Vec::new();
		for found in STRAIGHT
			.captures_iter(text)
			.chain(CURVED.captures_iter(text))
		{
			passages.push(found[1].to_string());
		}
		// A line of blockquote is a passage of its own, quotation marks or not.
		if let Some(quoted) = text.trim_start().strip_prefix('>') {
			passages.push(CITED.replace_all(quoted, "").into_owned());
		}
		for passage in passages {
			if passage.split_whitespace().count() >= LEAST_WORDS {
				quotations.push(Quotation {
					line: *line,
					text: passage.trim().to_string(),
					cited: here.clone(),
				});
			}
		}
	}
	paragraph.clear();
}

fn numbers(list: &str) -> Vec<i64> {
	list.split(|c: char| !c.is_ascii_digit())
		.filter(|part| !part.is_empty())
		.filter_map(|part| part.parse().ok())
		.collect()
}

/// The words of a quotation that have to be found: it is cut where it leaves words out.
fn pieces(quote: &str) -> Vec<String> {
	quote
		.split("[...]")
		.flat_map(|part| part.split("..."))
		.map(fold)
		.filter(|piece| piece.chars().count() >= LEAST_PIECE)
		.collect()
}

/// Text as the check compares it: one case, one kind of quotation mark and of dash, no emphasis,
/// single spaces.
fn fold(text: &str) -> String {
	let mut out = String::with_capacity(text.len());
	for c in text.chars() {
		match c {
			'\u{00ad}' | '*' | '`' | '_' => {}
			'\u{00a0}' | '\u{2009}' | '\u{202f}' => out.push(' '),
			'‘' | '’' | '‚' | '‛' | '′' => out.push('\''),
			'“' | '”' | '„' | '‟' | '″' => out.push('"'),
			'–' | '—' | '−' | '‐' | '‑' => out.push('-'),
			'…' => out.push('.'),
			c => out.extend(c.to_lowercase()),
		}
	}
	out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn joined(stored: &super::sources::Stored) -> String {
	stored
		.units
		.iter()
		.map(|unit| unit.text.as_str())
		.collect::<Vec<_>>()
		.join("\n")
}

fn cut(text: &str, max: usize) -> String {
	let mut cut: String = text.chars().take(max).collect();
	if cut.chars().count() < text.chars().count() {
		cut.push('…');
	}
	cut
}

fn cited_list(ids: &[i64]) -> String {
	ids.iter()
		.map(|id| format!("[S{id}]"))
		.collect::<Vec<_>>()
		.join(" ")
}

#[cfg(test)]
mod tests;
