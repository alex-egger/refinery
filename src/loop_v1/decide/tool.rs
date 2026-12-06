//! `decide`: a decision weighed in the file, one action at a time.
//!
//! A question is opened with its options. Criteria are named with their weights, every option
//! is scored against every criterion from 1 to 5 — never without the reason — the risks go in
//! a register, and a decision point records what would reopen the decision; with a `watch`,
//! it becomes one watch of the search kind, named for the decision. `show` gives the weighted
//! totals, the matrix, the register and the points. A pair nobody scored is named as unscored
//! and left out of the totals, never read as a zero, because a missing judgement is not a bad
//! one. The answer ends with the sentence that keeps the numbers in their place: a score is
//! an argument written down with its reason, and not a measurement.
//!
//! One concern a file: the tool and its actions here, the weighing and the layout under
//! [`render`], the tests beside them under `tests`.

use std::sync::Arc;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::loop_v1::{
	decide::slug,
	memory::{Decision, Store, WatchKind, closed_reason, now, open_store},
};

mod render;
#[cfg(test)]
mod tests;

pub(crate) use render::{show_text, weighing};

/// The most characters a question holds.
const QUESTION: usize = 200;
/// The most characters one option, criterion, risk line or trigger holds.
const LINE: usize = 120;
/// The most characters a likelihood or an impact holds.
const WORD: usize = 40;
/// The most characters the reason of a score holds.
const REASON: usize = 300;
/// The fewest options a decision weighs: two at least, for there to be a choice.
const FEWEST_OPTIONS: usize = 2;
/// The most options one decision holds; more will not read across a row.
const MOST_OPTIONS: usize = 8;
/// The minutes between the runs of a watch a decision point became.
const WATCH_MINUTES: i64 = 15;
/// The sentence every `show` ends with: what the numbers are and are not.
pub(super) const NOT_A_MEASUREMENT: &str =
	"a score is an argument written down with its reason, and not a measurement.";

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DecideArgs {
	/// `open`: a decision with its options. `criterion`: one criterion and its weight.
	/// `score`: an option against a criterion, 1 to 5, with its reason. `risk`: one line of
	/// the register. `decision_point`: what would reopen the decision. `show`: the weighted
	/// totals, the matrix, the register and the points.
	pub action: String,
	/// For `open`: the question the decision weighs.
	#[serde(default)]
	pub question: Option<String>,
	/// For `open`: the options, two to eight, one line each. For `decision_point`: the
	/// options it would then hold.
	#[serde(default)]
	pub options: Option<Vec<String>>,
	/// For `criterion`: the criterion's name, one line.
	#[serde(default)]
	pub name: Option<String>,
	/// For `criterion`: a positive weight. The answer says the share of the whole it now
	/// holds.
	#[serde(default)]
	pub weight: Option<f64>,
	/// For `score`: the option, named as `open` held it.
	#[serde(default)]
	pub option: Option<String>,
	/// For `score`: the criterion, named as `criterion` named it.
	#[serde(default)]
	pub criterion: Option<String>,
	/// For `score`: 1 barely counts for the option on this criterion, 5 counts fully.
	#[serde(default)]
	pub score: Option<i64>,
	/// For `score`: why the option reads as it does on the criterion. A score is never taken
	/// without one.
	#[serde(default)]
	pub reason: Option<String>,
	/// For `risk`: the risk, one line.
	#[serde(default)]
	pub text: Option<String>,
	/// For `risk`: how likely it is, in the words the register keeps.
	#[serde(default)]
	pub likelihood: Option<String>,
	/// For `risk`: what it costs if it lands.
	#[serde(default)]
	pub impact: Option<String>,
	/// For `risk`: what is done about it beforehand.
	#[serde(default)]
	pub mitigation: Option<String>,
	/// For `decision_point`: what would reopen the decision, one line.
	#[serde(default)]
	pub trigger: Option<String>,
	/// For `decision_point`: true names a search watch to run for the trigger. The watch is
	/// named for the decision.
	#[serde(default)]
	pub watch: Option<bool>,
	/// The decision's number, as `open` named it. The latest when left out.
	#[serde(default)]
	pub decision: Option<i64>,
}

pub struct Decide;

impl Tool for Decide {
	const NAME: &'static str = "decide";
	type Error = ToolExecutionError;
	type Args = DecideArgs;
	type Output = String;

	fn description(&self) -> String {
		"Weigh a decision in the memory file and keep it there: open a question with its \
		 options, name the criteria and their weights, score every option against every \
		 criterion from 1 to 5 with the reason for the score, file the risks with their \
		 likelihood, impact and mitigation, and record the decision points that would reopen \
		 the decision — one of them can become a watch. show gives the weighted totals, the \
		 matrix, the register and the points. A pair nobody scored is left out of the totals, \
		 never read as a zero. A score is an argument written down with its reason, and not a \
		 measurement."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["action"],"properties":{
			"action":{"type":"string","description":"open, criterion, score, risk, decision_point or show"},
			"question":{"type":"string","description":"For open: the question the decision weighs"},
			"options":{"type":"array","items":{"type":"string"},"description":"For open: two to eight options, one line each. For decision_point: the options it would then hold"},
			"name":{"type":"string","description":"For criterion: the criterion's name, one line"},
			"weight":{"type":"number","description":"For criterion: a positive weight; the answer says the share of the whole it holds"},
			"option":{"type":"string","description":"For score: the option, named as open held it"},
			"criterion":{"type":"string","description":"For score: the criterion, named as criterion named it"},
			"score":{"type":"integer","description":"For score: 1 barely counts for the option on this criterion, 5 counts fully"},
			"reason":{"type":"string","description":"For score: why the option reads as it does — a score is never taken without one"},
			"text":{"type":"string","description":"For risk: the risk, one line"},
			"likelihood":{"type":"string","description":"For risk: how likely it is, in the words the register keeps"},
			"impact":{"type":"string","description":"For risk: what it costs if it lands"},
			"mitigation":{"type":"string","description":"For risk: what is done about it beforehand"},
			"trigger":{"type":"string","description":"For decision_point: what would reopen the decision, one line"},
			"watch":{"type":"boolean","description":"For decision_point: true names a search watch to run for the trigger, named for the decision"},
			"decision":{"type":"integer","description":"The decision's number, as open named it; the latest when omitted"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		decide_in(&args, open_store()).await
	}
}

fn refused(text: String) -> ToolExecutionError {
	ToolExecutionError::other(text)
}

/// One line of a call: trimmed, its length kept, its control characters refused. `wanted` is
/// what the answer asks for when the line is missing or blank.
fn one_line(
	value: Option<&String>,
	most: usize,
	name: &str,
	wanted: &str,
) -> Result<String, ToolExecutionError> {
	let text = value.map(String::as_str).unwrap_or_default().trim();
	if text.is_empty() {
		return Err(refused(wanted.to_string()));
	}
	if text.chars().count() > most || text.chars().any(char::is_control) {
		return Err(refused(format!(
			"{name} is at most {most} characters on one line, not {text:?}"
		)));
	}
	Ok(text.to_string())
}

fn lines(
	values: Option<&Vec<String>>,
	fewest: usize,
	most: usize,
	wanted: &str,
) -> Result<Vec<String>, ToolExecutionError> {
	let Some(values) = values else {
		return Err(refused(wanted.to_string()));
	};
	let mut kept = Vec::new();
	for value in values {
		kept.push(one_line(
			Some(value),
			LINE,
			"option",
			"every option is one line, without control characters",
		)?);
	}
	if !(fewest..=most).contains(&kept.len()) {
		return Err(refused(format!(
			"{} — {} {} given, and it takes {} to {}",
			wanted,
			counted_options(kept.len()),
			if kept.len() == 1 { "is" } else { "are" },
			fewest,
			most
		)));
	}
	Ok(kept)
}

fn counted_options(n: usize) -> String {
	match n {
		1 => "1 option".to_string(),
		_ => format!("{n} options"),
	}
}

/// The decision a call acts on: the number it names, or the latest one. This is how the
/// leaves work on "this decision": the draft opens it, and the rest act on the latest.
async fn chosen(args: &DecideArgs, store: &Store) -> Result<Decision, ToolExecutionError> {
	let id = match args.decision {
		Some(id) => id,
		None => store
			.decide_latest()
			.await
			.map_err(|error| refused(format!("the decisions could not be read: {error}")))?
			.ok_or_else(|| {
				refused(
					"no decision is open yet: action open starts one with the question and \
					 its options"
						.to_string(),
				)
			})?,
	};
	store
		.decide_decision(id)
		.await
		.map_err(|error| refused(format!("the decision could not be read: {error}")))?
		.ok_or_else(|| refused(format!("there is no decision #{id} here")))
}

/// The tool's answer for one store, so a test gives its own.
pub(crate) async fn decide_in(
	args: &DecideArgs,
	store: Option<Arc<Store>>,
) -> Result<String, ToolExecutionError> {
	let Some(store) = store else {
		return Err(refused(format!(
			"decide weighs its decisions in the memory file, and none is open: {}",
			closed_reason()
		)));
	};
	match args.action.trim().to_ascii_lowercase().as_str() {
		"open" => open_in(args, &store).await,
		"criterion" => criterion_in(args, &store).await,
		"score" => score_in(args, &store).await,
		"risk" => risk_in(args, &store).await,
		"decision_point" => point_in(args, &store).await,
		"show" => show_in(args, &store).await,
		_ => Err(refused(format!(
			"action is open, criterion, score, risk, decision_point or show, not {:?}",
			args.action.trim()
		))),
	}
}

/// Open a decision with its options. A question already kept is not opened twice: the answer
/// names the one there is.
async fn open_in(args: &DecideArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let question = one_line(
		args.question.as_ref(),
		QUESTION,
		"question",
		"open needs the `question`: what the decision weighs",
	)?;
	let options = lines(
		args.options.as_ref(),
		FEWEST_OPTIONS,
		MOST_OPTIONS,
		"open needs the `options`: two to eight, one line each",
	)?;
	if let Some(kept) = store
		.decision_by_question(&question)
		.await
		.map_err(|error| refused(format!("the decisions could not be read: {error}")))?
	{
		return Ok(format!(
			"decide: that question is already here as decision #{} · \"{}\" · opened {} · \
			 slug {} · {} held · show totals it, and criterion, score, risk and \
			 decision_point act on it\n",
			kept.id,
			kept.question,
			kept.opened_at,
			kept.slug,
			counted_options(kept.options.len())
		));
	}
	let question_slug = slug::unique(store, &question)
		.await
		.map_err(|error| refused(format!("the slug could not be checked: {error}")))?;
	let id = store
		.decide_open(&question, &question_slug, &options)
		.await
		.map_err(|error| refused(format!("the decision could not be kept: {error}")))?;
	let mut out = format!(
		"decide: decision #{id} opened · \"{question}\" · slug {question_slug} · opened {}\n",
		now()
	);
	for (at, option) in options.iter().enumerate() {
		out.push_str(&format!("  {}. {option}\n", at + 1));
	}
	out.push_str(
		"name the criteria with action criterion, each with its weight; score every pair with \
		 action score, each with its reason; file the risks and the decision points; show \
		 totals the decision\n",
	);
	Ok(out)
}

/// Name one criterion and its weight, and say the share of the whole it now holds.
async fn criterion_in(args: &DecideArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let decision = chosen(args, store).await?;
	let id = decision.id;
	let name = one_line(
		args.name.as_ref(),
		LINE,
		"name",
		"criterion needs the `name`: the criterion, one line",
	)?;
	let weight = args.weight.ok_or_else(|| {
		refused(
			"criterion needs the `weight`: a positive number, and the answer says the share \
			 of the whole it holds"
				.to_string(),
		)
	})?;
	if !weight.is_finite() || weight <= 0.0 {
		return Err(refused(format!(
			"weight is a positive number, not {weight}"
		)));
	}
	let had = decision
		.criteria
		.iter()
		.find(|criterion| criterion.name == name)
		.map(|criterion| criterion.weight);
	store
		.decide_criterion(id, &name, weight)
		.await
		.map_err(|error| refused(format!("the criterion could not be kept: {error}")))?;
	// The share is said against the whole as it now stands, after the weight moved.
	let whole: f64 = store
		.decide_decision(id)
		.await
		.map_err(|error| refused(format!("the decision could not be read: {error}")))?
		.unwrap_or(decision)
		.criteria
		.iter()
		.map(|criterion| criterion.weight)
		.sum();
	let share = weight / whole * 100.0;
	let moved = match had {
		Some(had) => format!(" · replaces the weight of {had}"),
		None => String::new(),
	};
	Ok(format!(
		"decide: decision #{id} criterion {name} · weight {weight}{moved} · it holds {share:.0}% \
		 of the whole ({weight:.2} of {whole:.2}); score the pairs with action score\n"
	))
}

/// Score one pair, 1 to 5, never without its reason. An option or a criterion the decision
/// does not hold is refused by name; the same pair again replaces the score and says so.
async fn score_in(args: &DecideArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let decision = chosen(args, store).await?;
	let option = one_line(
		args.option.as_ref(),
		LINE,
		"option",
		"score needs the `option`: one the decision holds",
	)?;
	let criterion = one_line(
		args.criterion.as_ref(),
		LINE,
		"criterion",
		"score needs the `criterion`: one the decision holds",
	)?;
	let score = args
		.score
		.ok_or_else(|| refused("score needs the `score`: 1 to 5".to_string()))?;
	if !(1..=5).contains(&score) {
		return Err(refused(format!("score is 1 to 5, not {score}")));
	}
	let reason = one_line(
		args.reason.as_ref(),
		REASON,
		"reason",
		"score needs the `reason`: why the option reads as it does on the criterion — a \
		 score is never taken without one",
	)?;
	if !decision.options.iter().any(|held| held == &option) {
		return Err(refused(format!(
			"decision #{} holds no option {:?}; show names them",
			decision.id, option
		)));
	}
	if !decision.criteria.iter().any(|held| held.name == criterion) {
		return Err(refused(format!(
			"decision #{} holds no criterion {:?}; show names them",
			decision.id, criterion
		)));
	}
	let had = decision
		.scores
		.iter()
		.find(|kept| kept.option == option && kept.criterion == criterion)
		.map(|kept| kept.score);
	let kept = store
		.decide_score(decision.id, &option, &criterion, score, &reason)
		.await
		.map_err(|error| refused(format!("the score could not be kept: {error}")))?;
	if !kept {
		return Err(refused(format!(
			"decision #{} does not hold the pair {option:?} × {criterion:?}",
			decision.id
		)));
	}
	let replaced = match had {
		Some(had) => format!(" · replaces the {had} that was there"),
		None => String::new(),
	};
	Ok(format!(
		"decide: decision #{} {option} × {criterion} · {score} of 5 · \"{reason}\"{replaced} · \
		 show totals the decision\n",
		decision.id
	))
}

/// File one line of the register.
async fn risk_in(args: &DecideArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let decision = chosen(args, store).await?;
	let text = one_line(
		args.text.as_ref(),
		LINE,
		"text",
		"risk needs the `text`: what could go wrong, one line",
	)?;
	let likelihood = one_line(
		args.likelihood.as_ref(),
		WORD,
		"likelihood",
		"risk needs the `likelihood`: how likely it is",
	)?;
	let impact = one_line(
		args.impact.as_ref(),
		LINE,
		"impact",
		"risk needs the `impact`: what it costs if it lands",
	)?;
	let mitigation = one_line(
		args.mitigation.as_ref(),
		LINE,
		"mitigation",
		"risk needs the `mitigation`: what is done about it beforehand",
	)?;
	store
		.decide_add_risk(decision.id, &text, &likelihood, &impact, &mitigation)
		.await
		.map_err(|error| refused(format!("the risk could not be kept: {error}")))?;
	Ok(format!(
		"decide: decision #{} risk R{} · {text} · likelihood {likelihood} · impact {impact} · \
		 mitigation {mitigation} · show reads the register\n",
		decision.id,
		decision.risks.len() + 1
	))
}

/// Record what would reopen the decision, and the options it would then hold. With a
/// `watch`, it becomes one watch of the search kind, named for the decision, and the answer
/// names it.
async fn point_in(args: &DecideArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let decision = chosen(args, store).await?;
	let trigger = one_line(
		args.trigger.as_ref(),
		LINE,
		"trigger",
		"decision_point needs the `trigger`: what would reopen the decision, one line",
	)?;
	let options = lines(
		args.options.as_ref(),
		1,
		MOST_OPTIONS,
		"decision_point needs the `options`: what it would then hold, one line each",
	)?;
	let mut watch = String::new();
	let mut became = String::from(" · no watch");
	if args.watch.unwrap_or(false) {
		let named = name_watch(store, &decision, &trigger)
			.await
			.map_err(|error| refused(format!("the watch could not be named: {error}")))?;
		match named {
			Some(named) => {
				became = format!(
					" · it became the watch {named}, a search run every {WATCH_MINUTES} \
					 minutes; watch run {named} reads it"
				);
				watch = named;
			}
			None => {
				became = " · no watch: every name the decision could give one is taken, and \
				          the trigger stands alone"
					.to_string();
			}
		}
	}
	store
		.decide_add_point(decision.id, &trigger, &options, &watch)
		.await
		.map_err(|error| refused(format!("the decision point could not be kept: {error}")))?;
	Ok(format!(
		"decide: decision #{} point P{} · {trigger} · would hold: {}{became}\n",
		decision.id,
		decision.points.len() + 1,
		options.join(", ")
	))
}

/// The watch a decision point becomes: named for the decision, a search of its trigger. The
/// decision's slug is unique, so the first name is free unless a watch of the user's own
/// took it; then a suffix follows, and if every name is taken the point stands alone.
async fn name_watch(
	store: &Store,
	decision: &Decision,
	trigger: &str,
) -> sqlx::Result<Option<String>> {
	let first = format!("decide-{}", decision.slug);
	for attempt in 0..9 {
		let name = if attempt == 0 {
			first.clone()
		} else {
			format!("{first}-{attempt}")
		};
		if store
			.add_watch(&name, WatchKind::Search, trigger, "", WATCH_MINUTES)
			.await?
			.is_some()
		{
			return Ok(Some(name));
		}
	}
	Ok(None)
}

/// The weighted totals, the matrix, the register and the points.
async fn show_in(args: &DecideArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let decision = chosen(args, store).await?;
	let mut text = show_text(&decision, &now());
	if !text.ends_with('\n') {
		text.push('\n');
	}
	Ok(text)
}
