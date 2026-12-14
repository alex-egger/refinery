//! `/kill-chain` and `/build-chain`: a tab that talks to one chain analyst, and nothing else.
//!
//! The command puts a tab in an analyst's session: from then on every line typed there is that
//! analyst's next question, and its answer lands in the same tab's chat. No report is written to
//! a file: the session's chat is the whole deliverable.
//!
//! Each question is one briefed run on the specialist's own pack (`kill_chain` or `build_chain`,
//! from the one specialist list), under the tab's model, started as a background job and
//! delivered through the job sink the TUI's loop owns, exactly as `/audit` starts the host audit.
//! A briefed run remembers nothing of the run before it, so the session keeps the last exchanges
//! and carries them into the next brief: that is what makes a tab a session rather than a row of
//! unrelated answers.
//!
//! The registry is process-global and keyed by the tab's session id, as the games in
//! `wargame::tabs` are: a job runs detached from the tab's state, so what a tab asked and what
//! it was told cannot live in `SessionState`.
//!
//! The run itself goes through [`ChainRunner`], the way `/audit`'s does: the command starts the
//! real runner, a briefed run, and a test can put a fake in its place, so no test reaches a
//! model.

use std::{
	borrow::Cow,
	collections::BTreeMap,
	sync::{Arc, Mutex, MutexGuard},
};

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use refinery_base::Error;
use refinery_base::ModelSpec;
use refinery_base::SwarmRole;
use refinery_base::{Result, dotenv::Env};
use refinery_budget::SubagentRunLimits;
use refinery_swarm::{
	delegate::{Brief, BriefedReport, run_briefed},
	subagent_role_preamble,
};
use refinery_toolpack::{ToolPackRequest, compile};
use refinery_tools::{
	session::{SessionScope, spawn_with_session_scope},
	workspace::current_interactive_session,
};
use refinery_tui::{
	FrontEnd,
	theme::{TEXT_BODY, TEXT_DIM, format_tokens},
};

use crate::swarm_jobs::{job_sink, swarm_job_future, track_job_handle};

/// The run's limits: thirty turns, a token cap, and a dollar and a half at most. A chain
/// question is one read of the public record, where the audit's forty turns walk ten layers of
/// a machine.
const MAX_TURNS: usize = 30;
const MAX_TOKENS: u64 = 200_000;
const MAX_COST_USD: f64 = 1.5;

/// How many exchanges a session carries into the next brief, and how much of each answer. A
/// briefed run starts with nothing, so this is the whole of its memory: six exchanges is a
/// conversation, and more than that would spend the run's turns re-reading what it already said.
const MAX_EXCHANGES: usize = 6;
const MAX_ANSWER_CHARS: usize = 4_000;

/// The two analysts a tab can be put in session with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chain {
	/// The loop from a sensor to an effector, as public doctrine describes it.
	Kill,
	/// The industrial loop that fields a weapon, from the public record.
	Build,
}

impl Chain {
	/// The specialist the run is briefed as, from the one specialist list.
	fn role(self) -> SwarmRole {
		match self {
			Self::Kill => SwarmRole::KillChain,
			Self::Build => SwarmRole::BuildChain,
		}
	}

	/// The command that enters and leaves the session.
	fn slash(self) -> &'static str {
		match self {
			Self::Kill => "/kill-chain",
			Self::Build => "/build-chain",
		}
	}

	/// The analyst's name, as the tab, the cards and the job titles carry it.
	fn title(self) -> &'static str {
		match self {
			Self::Kill => "kill chain",
			Self::Build => "build chain",
		}
	}

	/// The label the ledger and `/usage` record this run's calls under.
	fn label(self) -> &'static str {
		match self {
			Self::Kill => "kill-chain",
			Self::Build => "build-chain",
		}
	}

	/// What the analyst reads, in the one line a card has room for.
	fn reads(self) -> &'static str {
		match self {
			Self::Kill => "the sensor-to-effector loop as public doctrine describes it",
			Self::Build => "the industrial loop that fields a weapon, from the public record",
		}
	}
}

/// One exchange in an analyst's session: what the tab asked, and what it was told.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Exchange {
	question: String,
	answer: String,
}

/// What a tab's analyst session holds: which analyst it talks to, what it has covered, and
/// whether a run is out.
#[derive(Debug, Clone)]
struct Analyst {
	chain: Chain,
	exchanges: Vec<Exchange>,
	running: bool,
}

/// The analysts' sessions, by the tab that holds one.
static ANALYSTS: Mutex<BTreeMap<u64, Analyst>> = Mutex::new(BTreeMap::new());

fn analysts() -> MutexGuard<'static, BTreeMap<u64, Analyst>> {
	ANALYSTS
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Put a tab in `chain`'s session, and hand back the analyst that was there and how much it had
/// covered. A tab talks to one analyst: what the one it replaces answered is not carried on.
fn enter(session: u64, chain: Chain) -> Option<(Chain, usize)> {
	let mut analysts = analysts();
	let previous = analysts
		.get(&session)
		.map(|analyst| (analyst.chain, analyst.exchanges.len()));
	analysts.insert(
		session,
		Analyst {
			chain,
			exchanges: Vec::new(),
			running: false,
		},
	);
	previous
}

/// Take a tab out of its analyst's session, and hand back which analyst it was and how much it
/// had covered.
pub(crate) fn leave(session: u64) -> Option<(Chain, usize)> {
	analysts()
		.remove(&session)
		.map(|analyst| (analyst.chain, analyst.exchanges.len()))
}

/// The analyst a tab is in session with, if it is in one. What the composer routes a plain line
/// to instead of the tab's own model.
pub(crate) fn session_chain(session: u64) -> Option<Chain> {
	analysts().get(&session).map(|analyst| analyst.chain)
}

/// Whether a tab's analyst is still answering. A session is not changed while one is: the answer
/// would come back to a tab that had stopped asking for it.
fn busy(session: u64) -> bool {
	analysts()
		.get(&session)
		.is_some_and(|analyst| analyst.running)
}

/// Mark a tab's analyst as answering. `false` when one is already at work: two runs on one tab
/// would answer each other and file their exchanges out of order.
fn begin(session: u64) -> bool {
	let mut analysts = analysts();
	match analysts.get_mut(&session) {
		Some(analyst) if !analyst.running => {
			analyst.running = true;
			true
		}
		_ => false,
	}
}

/// A tab's analyst is free to take a question again, whatever became of the last one.
fn release(session: u64) {
	if let Some(analyst) = analysts().get_mut(&session) {
		analyst.running = false;
	}
}

/// File an exchange under the tab that asked it, and keep the last few.
fn finish(session: u64, question: &str, answer: &str) {
	let mut analysts = analysts();
	let Some(analyst) = analysts.get_mut(&session) else {
		return;
	};
	analyst.running = false;
	analyst.exchanges.push(Exchange {
		question: question.to_string(),
		answer: clip(answer),
	});
	let dropped = analyst.exchanges.len().saturating_sub(MAX_EXCHANGES);
	analyst.exchanges.drain(..dropped);
}

/// What a tab's analyst has already been asked, and what it answered.
fn exchanges(session: u64) -> Vec<Exchange> {
	analysts()
		.get(&session)
		.map(|analyst| analyst.exchanges.clone())
		.unwrap_or_default()
}

/// The first `MAX_ANSWER_CHARS` characters of an answer, with a line saying where the rest is.
/// The brief is a prompt, not an archive: an answer longer than this is the tab's to read, not
/// the next run's to read again.
fn clip(answer: &str) -> String {
	if answer.chars().count() <= MAX_ANSWER_CHARS {
		return answer.to_string();
	}
	let kept: String = answer.chars().take(MAX_ANSWER_CHARS).collect();
	format!("{kept}\n[… the rest of this answer is in the tab's chat]")
}

/// One question to an analyst: what it is asked, what the session already covered, and the tab
/// the answer belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ChainJob {
	chain: Chain,
	question: String,
	history: Vec<Exchange>,
	session: u64,
	model: ModelSpec,
}

impl ChainJob {
	/// The prompt the run is handed: what the session already covered, the question, and how the
	/// run ends.
	fn prompt(&self) -> String {
		let mut out = String::new();
		if !self.history.is_empty() {
			out.push_str("This session has already covered what follows.");
			out.push_str(" Answer the new question in that light, and do not repeat it.");
			out.push_str("\n\n");
			for exchange in &self.history {
				out.push_str(&format!("Question: {}\n", exchange.question));
				out.push_str(&format!("Answer: {}\n\n", exchange.answer));
			}
		}
		out.push_str(&format!(
			"The question this run answers: {}\n\n",
			self.question
		));
		out.push_str(
			"Read the public record with the tools you have, cite what you keep as [S12],",
		);
		out.push_str(" and say what the record does not show.");
		out.push_str(" This is analysis of what is published: no real operation is planned");
		out.push_str(" and nothing real is targeted.");
		out.push_str("\n\n");
		out.push_str(
			"Your answer is the run's final prose and it lands in the session's chat,",
		);
		out.push_str(" so write no file and call no tool to deliver it.");
		out.push_str(" The user runs every action themselves, and you change nothing.");
		out
	}

	/// The brief the analyst runs under: its own preamble as the instructions, its pack as the
	/// tools, the prompt, the tab's model, and the run's limits.
	fn brief(&self) -> Brief {
		let pack = compile(&ToolPackRequest::new(self.chain.role().as_str(), 1, 4));
		Brief {
			label: Cow::Borrowed(self.chain.label()),
			instructions: subagent_role_preamble(self.chain.role(), 1, 4, true),
			prompt: self.prompt(),
			tools: pack.names.iter().map(|name| Cow::Borrowed(*name)).collect(),
			extra_tools: Vec::new(),
			model: Some(self.model.clone()),
			limits: SubagentRunLimits {
				max_turns: MAX_TURNS,
				max_tokens: Some(MAX_TOKENS),
				max_cost_usd: Some(MAX_COST_USD),
			},
		}
	}

	/// What the run came back with: the report a tool ended it with, or everything it wrote.
	/// This is what the next brief carries, so it is the prose alone.
	fn answer(&self, report: &BriefedReport) -> String {
		report
			.final_report
			.clone()
			.unwrap_or_else(|| report.output.clone())
			.trim()
			.to_string()
	}

	/// The answer as the tab shows it: the prose, then what the run took.
	fn shown(&self, answer: &str, report: &BriefedReport) -> String {
		format!(
			"{answer}\n\n· {} tokens · ${:.4} · this answer stays in this tab",
			format_tokens(report.tokens_used),
			report.cost_usd
		)
	}
}

/// How a chain question is run. The command starts the real one, a briefed run under the tab's
/// session scope; a test can put a fake in its place, so no test reaches a model.
trait ChainRunner: Send + Sync + 'static {
	fn run_chain(
		&self,
		job: ChainJob,
	) -> impl std::future::Future<Output = std::result::Result<String, Error>> + Send;
}

/// The runner a real question runs on: a briefed run on the specialist's pack, and the exchange
/// filed under the tab that asked it.
struct RealChain {
	env: Env,
}

impl ChainRunner for RealChain {
	async fn run_chain(&self, job: ChainJob) -> std::result::Result<String, Error> {
		let report = run_briefed(job.brief(), &self.env).await;
		let answer = job.answer(&report);
		// What the chat shows and what the next brief carries are the same words: a session that
		// remembers an answer the screen does not show is not a session.
		finish(job.session, &job.question, &answer);
		Ok(job.shown(&answer, &report))
	}
}

/// `/kill-chain [<question>|off]` and `/build-chain [<question>|off]`: the tab enters the
/// analyst's session, asks its first question, or leaves the session.
pub(super) async fn handle_chain_command(
	tui: &mut dyn FrontEnd,
	chain: Chain,
	arg: &str,
	model: &ModelSpec,
) -> Result<()> {
	let arg = arg.trim();
	let Some(session) = current_interactive_session() else {
		return tui.commit_error(
			"this command runs in a tab, and this one has no session to put an analyst in",
		);
	};
	// One analyst, one run: a session that changed while its run was out would file the answer
	// under a tab that had stopped asking for it.
	if busy(session) {
		return tui.commit_error(&format!(
			"the {} analyst is still answering: wait for it, or /tasks cancel it, before changing this tab's session",
			chain.title()
		));
	}
	if arg == "off" {
		return match leave(session) {
			Some((left, carried)) => tui.commit_system_note(
				&format!("{} · session left", left.title()),
				left_lines(left, carried),
			),
			None => tui.commit_error(
				"this tab is not in a chain analyst's session, so there is nothing to leave",
			),
		};
	}
	let previous = enter(session, chain);
	if arg.is_empty() {
		return tui.commit_system_note(
			&format!("{} · session", chain.title()),
			session_lines(chain, previous),
		);
	}
	ask(tui, chain, session, arg, model).await
}

/// Ask the tab's analyst a question: the line the tab shows, then the run as a background job
/// whose answer lands in the same tab. This is what a plain line typed in an analyst's session
/// reaches, and what the command reaches with a question.
pub(crate) async fn ask(
	tui: &mut dyn FrontEnd,
	chain: Chain,
	session: u64,
	question: &str,
	model: &ModelSpec,
) -> Result<()> {
	if !begin(session) {
		return tui.commit_error(&format!(
			"the {} analyst is still answering: wait for it, or /tasks cancel it",
			chain.title()
		));
	}
	// A run with no model to argue with is a card, not a crash: an `Err` out of a slash command
	// is fatal to the terminal. `/audit` says the same thing its own way.
	let env = match Env::new() {
		Ok(env) => env,
		Err(error) => {
			release(session);
			return tui.commit_error(&format!(
				"the {} analyst needs a model to answer with: {error}",
				chain.title()
			));
		}
	};
	let runner = Arc::new(RealChain { env });
	start(tui, chain, session, question, model, &runner).await
}

/// Start the run: the question as the tab shows it, then the job under the tab's session scope,
/// on whichever runner it is given. The runner rides the job by its `Arc`, because the job
/// outlives the command that started it.
async fn start<R: ChainRunner>(
	tui: &mut dyn FrontEnd,
	chain: Chain,
	session: u64,
	question: &str,
	model: &ModelSpec,
	runner: &Arc<R>,
) -> Result<()> {
	let job = ChainJob {
		chain,
		question: question.to_string(),
		history: exchanges(session),
		session,
		model: model.clone(),
	};
	tui.commit_system_note(
		&format!("{} · question", chain.title()),
		question_lines(&job),
	)?;
	let Some((sink, tx)) = job_sink() else {
		release(session);
		return tui.commit_error(
			"no job sink is open for this tab, so the analyst has nowhere to answer; ask again from the session itself",
		);
	};
	let scope = SessionScope::capture();
	let runner = Arc::clone(runner);
	let run = swarm_job_future(
		format!("{} · answer", chain.title()),
		async move { runner.run_chain(job).await },
		sink,
		Some(session),
		tx,
	);
	let handle = spawn_with_session_scope(scope, run);
	track_job_handle(handle, Some(session));
	Ok(())
}

/// The card a bare command commits: what this tab now is, what the analyst reads, what a question
/// costs, and how to leave.
fn session_lines(chain: Chain, previous: Option<(Chain, usize)>) -> Vec<Line<'static>> {
	let body = Style::default().fg(TEXT_BODY);
	let dim = Style::default().fg(TEXT_DIM);
	let mut lines = vec![
		Line::from(Span::styled(
			format!("this tab now talks to the {} analyst", chain.title()),
			body,
		)),
		Line::from(Span::styled(
			"every line you type here is its next question",
			body,
		)),
		Line::from(Span::styled(format!("it reads {}", chain.reads()), dim)),
		Line::from(Span::styled(
			"its answers stay in this tab's chat: no file is written",
			dim,
		)),
		Line::from(Span::styled(
			"each question is a fresh run that carries the session's last exchanges",
			dim,
		)),
		Line::from(Span::styled(
			format!("at most ${MAX_COST_USD:.2} and {MAX_TURNS} turns a question"),
			dim,
		)),
		Line::from(Span::styled("it runs on this tab's model", dim)),
		Line::from(Span::styled(
			format!("{} off leaves the session", chain.slash()),
			dim,
		)),
	];
	if let Some((previous, carried)) = previous {
		lines.push(Line::from(Span::styled(
			format!(
				"it replaces the {} analyst, whose {carried} exchange(s) are dropped",
				previous.title()
			),
			dim,
		)));
	}
	lines
}

/// The card a question commits: the words that were typed, what the run carries, and what it may
/// spend.
fn question_lines(job: &ChainJob) -> Vec<Line<'static>> {
	let body = Style::default().fg(TEXT_BODY);
	let dim = Style::default().fg(TEXT_DIM);
	let mut lines = vec![Line::from(Span::styled(job.question.clone(), body))];
	if !job.history.is_empty() {
		lines.push(Line::from(Span::styled(
			format!(
				"it carries the {} exchange(s) this session already covered",
				job.history.len()
			),
			dim,
		)));
	}
	lines.push(Line::from(Span::styled(
		format!("at most ${MAX_COST_USD:.2} in {MAX_TURNS} turns"),
		dim,
	)));
	lines.push(Line::from(Span::styled(
		"the answer lands here, and no file is written",
		dim,
	)));
	lines
}

/// The card `off` commits: the tab answers with its own model again, and what is not carried on.
fn left_lines(chain: Chain, carried: usize) -> Vec<Line<'static>> {
	vec![
		Line::from(Span::styled(
			"this tab answers with its own model again",
			Style::default().fg(TEXT_BODY),
		)),
		Line::from(Span::styled(
			format!("the {} analyst is not asked again", chain.title()),
			Style::default().fg(TEXT_DIM),
		)),
		Line::from(Span::styled(
			format!("{carried} exchange(s) it answered are not carried into a later session"),
			Style::default().fg(TEXT_DIM),
		)),
		Line::from(Span::styled(
			"they are still in this tab's chat",
			Style::default().fg(TEXT_DIM),
		)),
	]
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A briefed run's report as the runner hands it back.
	fn briefed(
		output: &str,
		final_report: Option<&str>,
		tokens: u64,
		cost: f64,
	) -> BriefedReport {
		BriefedReport {
			output: output.to_string(),
			final_report: final_report.map(str::to_string),
			cost_usd: cost,
			tokens_used: tokens,
			cached_tokens: 0,
		}
	}

	/// A question with nothing behind it, asked from a tab no other test uses: the registry is
	/// process-global, so each test keeps to its own id.
	fn job(chain: Chain, session: u64, question: &str) -> ChainJob {
		ChainJob {
			chain,
			question: question.to_string(),
			history: Vec::new(),
			session,
			model: ModelSpec::Local,
		}
	}

	/// The lines of a card, as one string to look a sentence up in.
	fn card(lines: Vec<Line<'static>>) -> String {
		lines
			.iter()
			.map(|line| line.to_string())
			.collect::<Vec<_>>()
			.join("\n")
	}

	#[test]
	fn each_analyst_runs_on_its_own_pack_and_writes_nothing() {
		for (chain, tool, title) in [
			(Chain::Kill, "web_search", "Kill Chain Analyst"),
			(Chain::Build, "sam_lookup", "Build Chain Analyst"),
		] {
			let brief = job(chain, 900_101, "how long does the loop take?").brief();
			assert_eq!(brief.label, chain.label());
			assert_eq!(brief.limits.max_turns, MAX_TURNS);
			assert_eq!(brief.limits.max_tokens, Some(MAX_TOKENS));
			assert_eq!(brief.limits.max_cost_usd, Some(MAX_COST_USD));
			// The tab's model is the run's model, so the state's --model is real.
			assert_eq!(brief.model, Some(ModelSpec::Local));
			// The instructions are the specialist's own preamble, method and all.
			assert!(brief.instructions.contains(title), "{chain:?}");
			assert!(brief.instructions.contains("read-only specialist"));
			assert!(brief.tools.iter().any(|name| name == tool), "{chain:?}");
			assert!(brief.tools.iter().any(|name| name == "escalate_blocker"));
			for forbidden in [
				"write_file",
				"patch_lines",
				"delegate_task",
				"swarm_orchestrate",
			] {
				assert!(
					!brief.tools.iter().any(|name| name == forbidden),
					"{chain:?} may not call {forbidden}"
				);
			}
		}
	}

	#[test]
	fn the_prompt_carries_the_session_and_says_where_the_answer_goes() {
		let mut asked = job(Chain::Kill, 900_102, "what does a kill web change?");
		let prompt = asked.prompt();
		assert!(
			prompt.contains("The question this run answers: what does a kill web change?"),
			"{prompt}"
		);
		assert!(prompt.contains("lands in the session's chat"), "{prompt}");
		assert!(prompt.contains("no real operation is planned"), "{prompt}");
		assert!(!prompt.contains("already covered"), "{prompt}");
		// A follow-up is asked in the light of what the session already covered.
		asked.history = vec![Exchange {
			question: "how long does find take?".to_string(),
			answer: "minutes, when the cue is a track".to_string(),
		}];
		let prompt = asked.prompt();
		assert!(prompt.contains("already covered"), "{prompt}");
		assert!(
			prompt.contains("Question: how long does find take?"),
			"{prompt}"
		);
		assert!(
			prompt.contains("Answer: minutes, when the cue is a track"),
			"{prompt}"
		);
	}

	#[test]
	fn the_answer_is_the_final_report_when_a_tool_ended_the_run_and_the_tab_sees_its_cost() {
		let asked = job(Chain::Build, 900_103, "where did the line freeze?");
		let report = briefed(
			"reading the budget books.\n[[FINAL]]:the design froze in 2019",
			Some("the design froze in 2019"),
			12_000,
			0.0312,
		);
		assert_eq!(asked.answer(&report), "the design froze in 2019");
		let shown = asked.shown("the design froze in 2019", &report);
		assert!(shown.starts_with("the design froze in 2019"), "{shown}");
		assert!(shown.contains(&format_tokens(12_000)), "{shown}");
		assert!(shown.contains("$0.0312"), "{shown}");
		// A run that ended without a report keeps everything it wrote.
		let said = briefed("  one paragraph, and no marker  ", None, 10, 0.0);
		assert_eq!(asked.answer(&said), "one paragraph, and no marker");
	}

	#[test]
	fn a_tab_is_in_one_analyst_session_at_a_time_and_leaves_it() {
		let tab = 900_104;
		assert_eq!(session_chain(tab), None);
		assert!(!busy(tab));
		assert_eq!(enter(tab, Chain::Kill), None);
		assert_eq!(session_chain(tab), Some(Chain::Kill));
		finish(tab, "q1", "a1");
		// A second analyst takes the tab, and the first's exchanges are not carried on.
		assert_eq!(enter(tab, Chain::Build), Some((Chain::Kill, 1)));
		assert_eq!(session_chain(tab), Some(Chain::Build));
		assert!(exchanges(tab).is_empty());
		assert_eq!(leave(tab), Some((Chain::Build, 0)));
		assert_eq!(session_chain(tab), None);
		assert_eq!(leave(tab), None);
	}

	#[test]
	fn a_run_in_flight_keeps_the_session_as_it_is() {
		let tab = 900_105;
		enter(tab, Chain::Kill);
		assert!(begin(tab));
		assert!(busy(tab));
		assert!(!begin(tab), "one analyst answers one question at a time");
		finish(tab, "q", "a");
		assert!(!busy(tab));
		assert!(begin(tab));
		release(tab);
		assert!(!busy(tab));
	}

	#[test]
	fn a_session_carries_its_last_exchanges_and_clips_a_long_answer() {
		let tab = 900_106;
		enter(tab, Chain::Build);
		for n in 0..(MAX_EXCHANGES + 2) {
			finish(tab, &format!("q{n}"), &format!("a{n}"));
		}
		let carried = exchanges(tab);
		assert_eq!(carried.len(), MAX_EXCHANGES);
		assert_eq!(carried[0].question, "q2");
		assert_eq!(
			carried[MAX_EXCHANGES - 1].answer,
			format!("a{}", MAX_EXCHANGES + 1)
		);
		let long = "x".repeat(MAX_ANSWER_CHARS + 10);
		finish(tab, "long", &long);
		let last = exchanges(tab).pop().expect("the exchange just filed");
		assert!(last.answer.starts_with(&"x".repeat(MAX_ANSWER_CHARS)));
		assert!(last.answer.contains("the rest of this answer"));
		assert_eq!(
			last.answer.chars().filter(|c| *c == 'x').count(),
			MAX_ANSWER_CHARS
		);
		// A character wider than a byte is never cut in half.
		let wide = "é".repeat(MAX_ANSWER_CHARS + 1);
		assert_eq!(
			clip(&wide).chars().filter(|c| *c == 'é').count(),
			MAX_ANSWER_CHARS
		);
	}

	#[test]
	fn the_cards_say_what_the_session_is_what_it_costs_and_how_to_leave() {
		let session = card(session_lines(Chain::Kill, None));
		assert!(
			session.contains("every line you type here is its next question"),
			"{session}"
		);
		assert!(session.contains("no file is written"), "{session}");
		assert!(
			session.contains("at most $1.50 and 30 turns a question"),
			"{session}"
		);
		assert!(
			session.contains("/kill-chain off leaves the session"),
			"{session}"
		);
		let replaced = card(session_lines(Chain::Build, Some((Chain::Kill, 3))));
		assert!(
			replaced.contains("replaces the kill chain analyst, whose 3 exchange(s)"),
			"{replaced}"
		);
		let mut asked = job(Chain::Build, 900_107, "what did reopening the line cost?");
		let question = card(question_lines(&asked));
		assert!(
			question.contains("what did reopening the line cost?"),
			"{question}"
		);
		assert!(question.contains("at most $1.50 in 30 turns"), "{question}");
		assert!(!question.contains("already covered"), "{question}");
		asked.history = vec![Exchange {
			question: "q".to_string(),
			answer: "a".to_string(),
		}];
		let question = card(question_lines(&asked));
		assert!(
			question.contains("the 1 exchange(s) this session already covered"),
			"{question}"
		);
		let left = card(left_lines(Chain::Kill, 2));
		assert!(left.contains("answers with its own model again"), "{left}");
		assert!(left.contains("2 exchange(s)"), "{left}");
	}
}
