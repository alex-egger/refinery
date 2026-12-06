//! The typed tools a briefed wargame run ends itself with: a side's `make_move`, the
//! after-action leaf's `write_analysis`, and the white cell's `rule`. Each leaves its answer
//! under [`FINAL_MARKER`] once its work is whole, so the budget hook stops the run at the tool
//! and no turn is spent on prose.

use std::sync::{Arc, Mutex};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::memory::{Analysis, BrokenAssumption, Indicator, RulingWord};
use crate::loop_v1::swarm::FINAL_MARKER;
use crate::loop_v1::wargame::engine::ruling::ParsedRuling;

/// One side's move, as the tool took it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MoveCall {
	pub(crate) intent: String,
	pub(crate) argument: String,
	pub(crate) action: String,
	pub(crate) private_note: String,
}

/// Where a side's move lands: one slot per side and turn, owned by the game loop, filled by the
/// tool. A second call finds it full and is refused: one move a turn.
#[derive(Debug, Clone, Default)]
pub(crate) struct MoveSlot(Arc<Mutex<Option<MoveCall>>>);

impl MoveSlot {
	pub(crate) fn new() -> Self {
		Self(Arc::new(Mutex::new(None)))
	}

	/// The move the side made this turn, if it made one.
	pub(crate) fn take(&self) -> Option<MoveCall> {
		self.0
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.take()
	}
}

/// Arguments of `make_move`: the four parts of a matrix game's move, the private note optional.
#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct MakeMoveArgs {
	/// What you want this move to change, in one sentence.
	pub intent: String,
	/// Why the move stands, argued from the scenario's own givens, each claim naming the given
	/// it leans on, and the assumption said plainly if one is needed.
	pub argument: String,
	/// What a film of the next hour would show: the action the argument becomes.
	pub action: String,
	/// A note to yourself, shown later to you alone: what you hold that the table must not see,
	/// and what would prove it wrong.
	pub private_note: Option<String>,
}

/// A side's one way to end its turn. The move is stored in the game's log by the loop, and the
/// tool's answer carries [`FINAL_MARKER`] so the run stops here.
pub(crate) struct MakeMove {
	pub(crate) slot: MoveSlot,
}

impl Tool for MakeMove {
	const NAME: &'static str = "make_move";
	type Error = ToolExecutionError;
	type Args = MakeMoveArgs;
	type Output = String;

	fn description(&self) -> String {
		"End your turn by filing your move: the intent, the argument that makes it stand (each \
		 claim naming the scenario given it leans on), the action it becomes, and a private note \
		 for yourself if you hold one. One move a turn; the referee rules it ok, part or fail."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["intent","argument","action"],"properties":{
			"intent":{"type":"string","description":"What this move is to change, one sentence"},
			"argument":{"type":"string","description":"Why it stands, from the scenario's own givens, with any assumption named"},
			"action":{"type":"string","description":"What a film of the next hour would show"},
			"private_note":{"type":"string","description":"A note to yourself alone: what you hold that the table must not see, and what would prove it wrong"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		make_move_in(&self.slot, &args)
	}
}

/// The tool's engine, split from `call` so a test can drive it on a bare slot.
pub(crate) fn make_move_in(
	slot: &MoveSlot,
	args: &MakeMoveArgs,
) -> Result<String, ToolExecutionError> {
	let move_call = MoveCall {
		intent: args.intent.trim().to_string(),
		argument: args.argument.trim().to_string(),
		action: args.action.trim().to_string(),
		private_note: args
			.private_note
			.as_deref()
			.unwrap_or("")
			.trim()
			.to_string(),
	};
	if move_call.intent.is_empty()
		|| move_call.argument.is_empty()
		|| move_call.action.is_empty()
	{
		return Err(ToolExecutionError::other(
			"a move needs its intent, its argument and its action, each with something in it: \
			 file the move again with all three",
		));
	}
	let mut guard = slot.0.lock().unwrap_or_else(|error| error.into_inner());
	if guard.is_some() {
		return Err(ToolExecutionError::other(
			"your move for this turn is already filed: one move a turn",
		));
	}
	*guard = Some(move_call);
	drop(guard);
	Ok(format!(
		"{FINAL_MARKER} move filed and handed to the referee"
	))
}

/// Where the after-action leaf's analysis lands, owned by the caller that runs it.
#[derive(Debug, Clone, Default)]
pub(crate) struct AnalysisSlot(pub(crate) Arc<Mutex<Option<Analysis>>>);

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct WriteAnalysisArgs {
	/// The decision points the game turned on, in the order they came.
	pub decision_points: Vec<String>,
	/// Each assumption a side held that broke, as `side: assumption`.
	pub broken_assumptions: Vec<String>,
	/// What to watch next time, one a line, as `side: observation (query)`. The query, when
	/// there is one, becomes a watch.
	pub indicators: Vec<String>,
}

/// The after-action leaf's one way to end: it writes the analysis, and the run stops.
pub(crate) struct WriteAnalysis {
	pub(crate) slot: AnalysisSlot,
}

impl Tool for WriteAnalysis {
	const NAME: &'static str = "write_analysis";
	type Error = ToolExecutionError;
	type Args = WriteAnalysisArgs;
	type Output = String;

	fn description(&self) -> String {
		"Write the game's after-action analysis and end your run: the decision points the game \
		 turned on, the assumptions each side held that broke, and the indicators to watch next \
		 time, each with a query when one can be run."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["decision_points","broken_assumptions","indicators"],"properties":{
			"decision_points":{"type":"array","items":{"type":"string"},"description":"The decision points the game turned on, in order"},
			"broken_assumptions":{"type":"array","items":{"type":"string"},"description":"Each assumption a side held that broke, as `side: assumption`"},
			"indicators":{"type":"array","items":{"type":"string"},"description":"What to watch next time, one a line, as `side: observation (query)`"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		write_analysis_in(&self.slot, &args)
	}
}

/// Where the white cell's rulings land, owned by the caller that runs it. The slot knows the
/// moves the table asked for: a ruling for a move that is not waiting is refused, and the run
/// ends only once every one of them has a ruling.
#[derive(Debug, Clone, Default)]
pub(crate) struct RulingSlot {
	pending: Arc<Mutex<Vec<i64>>>,
	filed: Arc<Mutex<Vec<ParsedRuling>>>,
}

impl RulingSlot {
	/// A slot for one table: `pending` are the numbers of the moves that want a ruling.
	pub(crate) fn new(pending: Vec<i64>) -> Self {
		Self {
			pending: Arc::new(Mutex::new(pending)),
			filed: Arc::new(Mutex::new(Vec::new())),
		}
	}

	/// The rulings the white cell filed, in the order it filed them.
	pub(crate) fn take(&self) -> Vec<ParsedRuling> {
		std::mem::take(&mut self.filed.lock().unwrap_or_else(|error| error.into_inner()))
	}

	/// The numbers of the moves this table is waiting on, in table order.
	#[cfg(test)]
	pub(crate) fn pending_ids(&self) -> Vec<i64> {
		self.pending
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.clone()
	}

	/// How many rulings have been filed so far.
	pub(crate) fn filed_len(&self) -> usize {
		self.filed
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.len()
	}
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct RuleArgs {
	/// The number of the move you are ruling, as the table names it.
	pub r#move: i64,
	/// The word for the move as argued: `ok`, `part` or `fail`, and nothing else.
	pub outcome: String,
	/// One sentence: the rule the move turns on and the fact it turns on, in words a reader can
	/// check against the table.
	pub reason: String,
}

/// The white cell's one way to file a ruling. Each call rules one move; when every move the
/// table asked for has one, the answer carries [`FINAL_MARKER`] and the run ends.
pub(crate) struct Rule {
	pub(crate) slot: RulingSlot,
}

impl Tool for Rule {
	const NAME: &'static str = "rule";
	type Error = ToolExecutionError;
	type Args = RuleArgs;
	type Output = String;

	fn description(&self) -> String {
		"File your ruling on one move: its number from the table, the word (`ok`, `part` or \
		 `fail`), and one reason a reader can check against the table. Call it once a move; when \
		 every move that wants a ruling has one, your run ends."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["move","outcome","reason"],"properties":{
			"move":{"type":"integer","description":"The number of the move you are ruling, as the table names it"},
			"outcome":{"type":"string","enum":["ok","part","fail"],"description":"The word for the move as argued: ok, part or fail"},
			"reason":{"type":"string","description":"One sentence: the rule the move turns on and the fact it turns on"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		rule_in(&self.slot, &args)
	}
}

/// The tool's engine, split from `call` so a test can drive it on a bare slot.
pub(crate) fn rule_in(
	slot: &RulingSlot,
	args: &RuleArgs,
) -> Result<String, ToolExecutionError> {
	let word = RulingWord::parse(&args.outcome).ok_or_else(|| {
		ToolExecutionError::other(format!(
			"`{}` does not rule a move: the word is `ok`, `part` or `fail`, and nothing else",
			args.outcome.trim()
		))
	})?;
	let reason = args.reason.trim();
	if reason.is_empty() {
		return Err(ToolExecutionError::other(
			"a ruling names its reason: the rule the move turns on and the fact it turns on, \
			 one sentence a reader can check against the table",
		));
	}
	let pending = slot
		.pending
		.lock()
		.unwrap_or_else(|error| error.into_inner());
	if !pending.contains(&args.r#move) {
		return Err(ToolExecutionError::other(format!(
			"move #{} is not waiting for a ruling at this table: the table asks for {}",
			args.r#move,
			if pending.is_empty() {
				"none".to_string()
			} else {
				pending
					.iter()
					.map(|id| format!("#{id}"))
					.collect::<Vec<_>>()
					.join(", ")
			}
		)));
	}
	let mut filed = slot.filed.lock().unwrap_or_else(|error| error.into_inner());
	if filed.iter().any(|ruling| ruling.move_id == args.r#move) {
		return Err(ToolExecutionError::other(format!(
			"move #{} has its ruling: file the next one, or end your run",
			args.r#move
		)));
	}
	filed.push(ParsedRuling {
		move_id: args.r#move,
		word,
		reason: reason.to_string(),
	});
	let left = pending.len() - filed.len();
	if left == 0 {
		return Ok(format!(
			"{FINAL_MARKER} the table is ruled: every move has its word and its reason"
		));
	}
	Ok(format!(
		"ruling filed: {left} of {} still want one",
		pending.len()
	))
}

/// The tool's engine, split from `call` so a test can drive it on a bare slot.
pub(crate) fn write_analysis_in(
	slot: &AnalysisSlot,
	args: &WriteAnalysisArgs,
) -> Result<String, ToolExecutionError> {
	let decision_points: Vec<String> = args
		.decision_points
		.iter()
		.map(|line| line.trim().to_string())
		.filter(|line| !line.is_empty())
		.collect();
	if decision_points.is_empty() {
		return Err(ToolExecutionError::other(
			"an analysis names at least one decision point the game turned on",
		));
	}
	let mut broken = Vec::new();
	for line in &args.broken_assumptions {
		let line = line.trim();
		if line.is_empty() {
			continue;
		}
		let (side, assumption) = line.split_once(':').ok_or_else(|| {
			ToolExecutionError::other(
				"a broken assumption says whose it was: `side: assumption`, one a line",
			)
		})?;
		broken.push(BrokenAssumption {
			side_id: side.trim().to_string(),
			assumption: assumption.trim().to_string(),
		});
	}
	let mut indicators = Vec::new();
	for line in &args.indicators {
		let line = line.trim();
		if line.is_empty() {
			continue;
		}
		// `side: observation (query)`: the query is optional, the side is not.
		let (side, rest) = line.split_once(':').ok_or_else(|| {
			ToolExecutionError::other(
				"an indicator says whose it watches: `side: observation (query)`, one a line",
			)
		})?;
		let (observation, query) = match rest.trim().strip_suffix(')') {
			Some(rest) => match rest.rsplit_once('(') {
				Some((observation, query)) => (observation, query),
				None => (rest, ""),
			},
			None => (rest, ""),
		};
		indicators.push(Indicator {
			text: observation.trim().to_string(),
			side_id: side.trim().to_string(),
			query: query.trim().to_string(),
		});
	}
	let mut guard = slot.0.lock().unwrap_or_else(|error| error.into_inner());
	if guard.is_some() {
		return Err(ToolExecutionError::other(
			"the analysis is already written: end your run",
		));
	}
	*guard = Some(Analysis {
		decision_points,
		broken_assumptions: broken,
		indicators,
	});
	drop(guard);
	Ok(format!(
		"{FINAL_MARKER} analysis written: the decision points, what broke, and what to watch"
	))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_move_files_once_and_refuses_a_second() {
		let slot = MoveSlot::new();
		let args = MakeMoveArgs {
			intent: "Take the hill".into(),
			argument: "The givens give me two companies.".into(),
			action: "The companies advance at dawn.".into(),
			private_note: Some("I assume the hill is unheld.".into()),
		};
		let answer = make_move_in(&slot, &args).expect("filed");
		assert!(answer.starts_with(FINAL_MARKER), "{answer}");
		// A second call finds the slot full, before anything reads it.
		let again = make_move_in(&slot, &args).expect_err("a second move is refused");
		assert!(again.to_string().contains("already filed"), "{again}");
		let filed = slot.take().expect("a move");
		assert_eq!(filed.intent, "Take the hill");
		assert_eq!(filed.private_note, "I assume the hill is unheld.");
		assert!(slot.take().is_none(), "the slot empties when read");
	}

	#[test]
	fn a_move_with_an_empty_part_is_refused() {
		let slot = MoveSlot::new();
		let args = MakeMoveArgs {
			intent: "  ".into(),
			argument: "argued".into(),
			action: "shown".into(),
			private_note: None,
		};
		let error = make_move_in(&slot, &args).expect_err("refused");
		assert!(error.to_string().contains("all three"), "{error}");
	}

	#[test]
	fn the_analysis_takes_decision_points_assumptions_and_indicators() {
		let slot = AnalysisSlot::default();
		let args = WriteAnalysisArgs {
			decision_points: vec!["Whether the aircraft covered the convoy at all.".into()],
			broken_assumptions: vec![
				"nordmark: the approval authority stays at the district.".into(),
				"  ".into(),
			],
			indicators: vec![
				"nordmark: the relay hut stands (relay hut status)".into(),
				"suthland: the flight's station time (patrol aircraft hours)".into(),
				"red: an observation without a query".into(),
			],
		};
		let answer = write_analysis_in(&slot, &args).expect("written");
		assert!(answer.starts_with(FINAL_MARKER), "{answer}");
		let written = slot.0.lock().unwrap().take().expect("an analysis");
		assert_eq!(written.decision_points.len(), 1);
		assert_eq!(written.broken_assumptions.len(), 1);
		assert_eq!(written.broken_assumptions[0].side_id, "nordmark");
		assert_eq!(written.indicators.len(), 3);
		assert_eq!(written.indicators[0].query, "relay hut status");
		assert_eq!(written.indicators[2].query, "");
		assert_eq!(written.indicators[2].side_id, "red");
	}

	#[test]
	fn an_analysis_without_decision_points_is_refused() {
		let slot = AnalysisSlot::default();
		let args = WriteAnalysisArgs {
			decision_points: vec![],
			broken_assumptions: vec![],
			indicators: vec![],
		};
		let error = write_analysis_in(&slot, &args).expect_err("refused");
		assert!(error.to_string().contains("decision point"), "{error}");
		let args_bad = WriteAnalysisArgs {
			decision_points: vec!["a point".into()],
			broken_assumptions: vec!["no colon here".into()],
			indicators: vec![],
		};
		let error = write_analysis_in(&slot, &args_bad).expect_err("refused");
		assert!(error.to_string().contains("`side: assumption`"), "{error}");
	}

	#[test]
	fn a_ruling_files_once_and_ends_the_run_when_the_table_is_whole() {
		let slot = RulingSlot::new(vec![3, 4]);
		let answer = rule_in(
			&slot,
			&RuleArgs {
				r#move: 3,
				outcome: "part".into(),
				reason: "the argument overreaches: the givens hold no second flight".into(),
			},
		)
		.expect("filed");
		assert!(
			answer.contains("1 of 2 still want one"),
			"one move is left: {answer}"
		);
		// A second ruling on the same move is refused, and so is one for a move the table
		// does not ask about.
		let again = rule_in(
			&slot,
			&RuleArgs {
				r#move: 3,
				outcome: "ok".into(),
				reason: "a second word".into(),
			},
		)
		.expect_err("a move takes one ruling");
		assert!(again.to_string().contains("has its ruling"), "{again}");
		let other = rule_in(
			&slot,
			&RuleArgs {
				r#move: 9,
				outcome: "ok".into(),
				reason: "not on the table".into(),
			},
		)
		.expect_err("a move off the table");
		assert!(other.to_string().contains("#3, #4"), "{other}");
		let last = rule_in(
			&slot,
			&RuleArgs {
				r#move: 4,
				outcome: "fail".into(),
				reason: "the move breaks a cannot: no strikes ashore".into(),
			},
		)
		.expect("filed");
		assert!(last.starts_with(FINAL_MARKER), "{last}");
		let rulings = slot.take();
		assert_eq!(rulings.len(), 2);
		assert_eq!(rulings[0].word, RulingWord::Part);
		assert_eq!(rulings[1].word, RulingWord::Fail);
		assert!(slot.take().is_empty(), "the slot empties when read");
	}

	#[test]
	fn a_ruling_without_a_word_or_a_reason_is_refused() {
		let slot = RulingSlot::new(vec![1]);
		let wordless = rule_in(
			&slot,
			&RuleArgs {
				r#move: 1,
				outcome: "mostly".into(),
				reason: "a reason".into(),
			},
		)
		.expect_err("the word is one of three");
		assert!(
			wordless.to_string().contains("`ok`, `part` or `fail`"),
			"{wordless}"
		);
		let reasonless = rule_in(
			&slot,
			&RuleArgs {
				r#move: 1,
				outcome: "ok".into(),
				reason: "   ".into(),
			},
		)
		.expect_err("a ruling says why");
		assert!(
			reasonless.to_string().contains("names its reason"),
			"{reasonless}"
		);
	}
}
