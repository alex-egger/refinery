//! The referee: one ruling a move, parsed from `<n> ok|part|fail - reason` lines, and
//! the two ways rulings arrive — a closure the machine asks at each table, or a channel
//! of already-parsed lines the TUI feeds.

use tokio::sync::mpsc;

use crate::loop_v1::memory::{RulingWord, StoredMove};

/// One parsed ruling: which move, what word, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedRuling {
	pub(crate) move_id: i64,
	pub(crate) word: RulingWord,
	pub(crate) reason: String,
}

/// Parse the referee's lines: `<n> ok|part|fail - reason`, one a line. The `-` may be `--` or an
/// em dash and the reason may be empty; a line that is not a ruling is refused with the line
/// named, so the referee can fix it and send the lot again.
pub(crate) fn parse_rulings(text: &str) -> Result<Vec<ParsedRuling>, String> {
	let mut out = Vec::new();
	for line in text.lines() {
		let line = line.trim();
		if line.is_empty() {
			continue;
		}
		let error = || {
			format!(
				"`{line}` is not a ruling: a ruling is `<n> ok|part|fail - reason`, one a line, \
				 with `n` a move's number from the table"
			)
		};
		let mut words = line.split_whitespace();
		let number = words
			.next()
			.ok_or_else(error)?
			.trim_start_matches('#')
			.parse::<i64>()
			.map_err(|_| error())?;
		let word = RulingWord::parse(words.next().ok_or_else(error)?).ok_or_else(|| {
			format!(
				"`{line}` does not rule: the word is `ok`, `part` or `fail`, and nothing else"
			)
		})?;
		let rest = words.collect::<Vec<_>>().join(" ");
		let reason = rest
			.strip_prefix("---")
			.or_else(|| rest.strip_prefix("--"))
			.or_else(|| rest.strip_prefix('-'))
			.or_else(|| rest.strip_prefix('—'))
			.unwrap_or(&rest)
			.trim()
			.to_string();
		out.push(ParsedRuling {
			move_id: number,
			word,
			reason,
		});
	}
	Ok(out)
}

/// Who rules. The closure is the headless way; the channel is the TUI's.
pub(crate) enum Referee {
	Asked(Box<AskRuling>),
	Lines(mpsc::UnboundedReceiver<ParsedRuling>),
}

/// The headless referee: asked at each table with the moves that still want a ruling.
pub(crate) type AskRuling = dyn FnMut(&[StoredMove]) -> Vec<ParsedRuling> + Send;
