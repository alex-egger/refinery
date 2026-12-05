//! The citation check, with no model in it. A report's `[S12]` has to be a stored source, and a
//! passage in quotation marks has to be in a source cited where it stands.

use std::{
	collections::{BTreeSet, HashMap},
	sync::LazyLock,
};

use regex::Regex;

use super::{Source, Store, stamp_before};

/// The fewest words a quotation has, to be a passage and not a phrase in quotes.
const LEAST_WORDS: usize = 5;
/// A piece of a quotation shorter than this is not looked for.
const LEAST_PIECE: usize = 4;
/// The most sources the answer lists.
const LISTED: usize = 50;

static CITED: LazyLock<Regex> =
	LazyLock::new(|| Regex::new(r#"\[(S\d+(?:\s*[,;–-]\s*S?\d+)*)\]"#).unwrap());
static STRAIGHT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"\n]+)""#).unwrap());
static CURVED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"“([^”\n]+)”"#).unwrap());

/// What a check found.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Checked {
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
pub(crate) struct Unverified {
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
	pub(crate) fn is_clean(&self) -> bool {
		self.dangling.is_empty() && self.unverified.is_empty()
	}

	/// The answer as the TUI and the shell show it, a line each.
	pub(crate) fn lines(&self) -> Vec<String> {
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
pub(crate) async fn check(store: &Store, text: &str) -> Checked {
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
mod tests {
	use std::time::Duration;

	use sqlx::SqlitePool;

	use super::*;
	use crate::loop_v1::memory::{Origin, sources::NewSource};

	fn app(pool: SqlitePool) -> Store {
		Store::on(pool, "/work/app")
	}

	async fn keep(store: &Store, name: &str, text: &str) -> i64 {
		store
			.put(&NewSource {
				url: &format!("https://a.test/{name}"),
				final_url: &format!("https://a.test/{name}"),
				origin: Origin::Web,
				published_at: "",
				path: "",
				title: name,
				content_type: "text/html",
				sha256: "0000".to_string(),
				status: 200,
				bytes: 100,
				units: vec![super::super::sources::Unit {
					label: "block 1".to_string(),
					text: text.to_string(),
				}],
			})
			.await
			.unwrap()
	}

	#[sqlx::test]
	async fn a_report_passes_when_its_citations_exist_and_its_quotations_are_in_them(
		pool: SqlitePool,
	) {
		let store = app(pool);
		let one = keep(
			&store,
			"budget",
			"The budget requests twelve hulls — the shipbuilding one, in the account. Total: $8.1B.",
		)
		.await;
		let two = keep(
			&store,
			"crs",
			"Russia has deployed additional air-defence batteries to Kaliningrad.",
		)
		.await;

		let clean = format!(
			"## Findings\n\nThe Navy wants twelve hulls [S{one}]. CRS wrote that “Russia has deployed additional air-defence batteries” [S{two}].\n\n```\n[S99] \"nothing in code is read\"\n```\n"
		);
		let found = check(&store, &clean).await;
		assert!(found.is_clean(), "{:#?}", found.lines());
		assert_eq!(
			(found.citations, found.sources, found.quotations),
			(2, 2, 1)
		);
		assert!(found.uncited.is_empty(), "{:?}", found.uncited);

		let third = keep(&store, "uncited", "Nobody cites this one.").await;
		let broken = format!(
			"The account “requests **twelve** hulls — the `shipbuilding` one” [S{one}].\n\n\
			 A line with a quote and no citation: \"Russia has deployed additional ground batteries\".\n\n\
			 The wrong source: “Russia has deployed additional batteries” [S{one}].\n\n\
			 Invented: “the budget buys twenty hulls” [S{two}].\n\n\
			 Dangling: something [S99], and again [S99].\n\n\
			 > nothing at all in blockquote form [S{one}]\n"
		);
		let found = check(&store, &broken).await;
		assert!(!found.is_clean());
		assert_eq!(found.dangling, vec![(9, 99)]);
		assert_eq!(found.sources, 2);
		assert_eq!(found.unverified.len(), 4, "{:#?}", found.unverified);
		// Quotation marks, emphasis and a dash did not get in the way of the first line.
		assert!(
			found.unverified.iter().all(|lost| lost.line != 1),
			"{:#?}",
			found.unverified
		);
		// With no citation where it stands, a quotation is looked for in every source the report cites.
		assert_eq!(found.unverified[0].line, 3);
		assert!(found.unverified[0].here.is_empty());
		assert_eq!(found.unverified[0].tried.len(), 3);
		assert_eq!(found.unverified[1].line, 5);
		assert_eq!(found.unverified[1].here, vec![one]);
		assert!(found.unverified[2].missing.contains("twenty"));
		assert_eq!(found.unverified[3].line, 11, "the blockquote");

		// The source fetched within the day and cited nowhere is named; the cited ones are not.
		let named: Vec<i64> = found.uncited.iter().map(|source| source.id).collect();
		assert_eq!(named, vec![third], "newest first");
		let shown = found.lines().join("\n");
		assert!(shown.contains("[S99] is not a stored source"), "{shown}");
		assert!(shown.contains("cited nowhere here: 1"), "{shown}");
		assert!(
			shown.contains("is in none of the report's sources"),
			"{shown}"
		);
		assert!(
			shown.contains(&format!("[S{third}] uncited · https://a.test/uncited")),
			"{shown}"
		);

		// A short phrase in quotation marks is not a passage, and an ellipsis leaves words out.
		let fine = format!(
			"It is a \"program of record\" and no more [S{one}]. The budget “requests twelve hulls ... in the account.” [S{one}]\n"
		);
		let found = check(&store, &fine).await;
		assert!(found.is_clean(), "{:#?}", found.lines());
		assert_eq!(found.quotations, 1);
	}

	#[test]
	fn text_is_compared_in_one_case_one_mark_and_single_spaces() {
		assert_eq!(
			fold("  The “Twelve” **hulls**\n— `now` "),
			"the \"twelve\" hulls - now"
		);
		assert_eq!(
			pieces("requests twelve hulls [...] in the account."),
			vec!["requests twelve hulls", "in the account."]
		);
		assert_eq!(pieces("twelve ... x"), vec!["twelve"]);
		assert_eq!(numbers("S12, S14; 15"), vec![12, 14, 15]);
		assert_eq!(cut("abcdefgh", 4), "abcd…");
		assert_eq!(cut("abcd", 8), "abcd");
	}

	#[sqlx::test]
	async fn a_source_fetched_long_ago_is_not_listed_as_uncited(pool: SqlitePool) {
		let store = app(pool);
		let id = keep(&store, "old", "Long ago.").await;
		sqlx::query("UPDATE sources SET fetched_at = '2020-01-01T00:00:00Z' WHERE id = ?")
			.bind(id)
			.execute(&store.pool)
			.await
			.unwrap();
		assert!(
			store
				.latest("https://a.test/old", Duration::from_secs(86_400))
				.await
				.unwrap()
				.is_none()
		);
		let found = check(&store, "No citations here.").await;
		assert!(found.uncited.is_empty(), "{:?}", found.uncited);
	}
}
