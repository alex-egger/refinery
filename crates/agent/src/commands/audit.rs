//! `/audit`: one run of the host audit, as a background job on the specialist's pack.
//!
//! The command commits one line — that it reads this machine, that what it reads goes to the
//! model on this tab so a local model keeps it here, and what it costs at most — and starts
//! the `blue_team` specialist under the tab's session scope: its preamble as the
//! instructions, its pack as the tools, and the question. When the run ends, the job writes
//! the report to `audits/<date>-<hostname>.md` and delivers it through the job sink the
//! TUI's loop owns. A bare `/audit` prints the usage.
//!
//! The run itself goes through [`AuditRunner`], the way the wargame's sides do: the command
//! starts the real runner, a briefed run, and the tests put a fake in its place, so no test
//! reaches a model.

use std::borrow::Cow;

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use refinery_base::Error;
use refinery_base::SwarmRole;
use refinery_base::error::Context as _;
use refinery_base::{Result, dotenv::Env};
use refinery_budget::SubagentRunLimits;
use refinery_swarm::{
	delegate::{Brief, BriefedReport, run_briefed},
	subagent_role_preamble,
};
use refinery_toolpack::{ToolPackRequest, compile};
use refinery_tools::{
	civil_from_days,
	session::{SessionScope, spawn_with_session_scope},
	workspace::{current_interactive_session, workspace_root},
};
use refinery_tui::{
	FrontEnd,
	theme::{TEXT_BODY, TEXT_DIM},
};

use crate::swarm_jobs::{job_sink, swarm_job_future, track_job_handle};

/// The layers `/audit` names: the actions of `host_audit`. A word after the command that is
/// one of these is where the run starts; the rest travel as the question's own words.
const LAYERS: &[&str] = &[
	"listeners",
	"processes",
	"persistence",
	"accounts",
	"boot",
	"logins",
	"changes",
	"trust",
	"packages",
	"summary",
];

/// The run's limits: forty turns, a token cap, and two dollars at most.
const MAX_TURNS: usize = 40;
const MAX_TOKENS: u64 = 250_000;
const MAX_COST_USD: f64 = 2.0;

/// The first lines of the report that ride the job's answer.
const FIRST_LINES: usize = 12;

/// One run of the audit: the layers it starts at, and the words of the question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuditJob {
	/// The layers named, in the order they were given, without repeats. None names the
	/// standing look.
	pub(crate) layers: Vec<&'static str>,
	/// The words that were not a layer, as the question the user asked.
	pub(crate) asked: String,
	/// The machine's own name, for the report's file name.
	pub(crate) hostname: String,
	/// The day of the run, as the report's file name carries it.
	pub(crate) date: String,
}

impl AuditJob {
	/// Where the run starts, as the question says it: the layers named, or the standing look
	/// of the whole machine.
	fn started_at(&self) -> String {
		if self.layers.is_empty() {
			"It is the standing look: `host_audit summary` first, then the layers it flags, \
			 in full, one call each."
				.to_string()
		} else {
			format!(
				"The layers named are where it starts: {}. Run each as one `host_audit` call \
				 with its action, and read what they flag.",
				self.layers.join(", ")
			)
		}
	}

	/// The question the run is handed.
	fn question(&self) -> String {
		let mut out = format!(
			"Run the host audit of this machine and write the report. {}\n",
			self.started_at()
		);
		if !self.asked.is_empty() {
			out.push_str(&format!(
				"\nThe words the run was given, as the question it answers: {}\n",
				self.asked
			));
		}
		out.push_str(
			"\nEvery layer is the machine telling on itself: say what each saw, what it \
			 could not read, and what no run of it can show. Never call the machine clean. \
			 Name every finding with its evidence and its time; the user runs every fix \
			 themselves, one command at a time, and you change nothing.\n\
			 \nEnd the run by writing the report as your final prose.",
		);
		out
	}

	/// The brief the specialist runs under: its preamble as the instructions, its pack as the
	/// tools, and the question, inside the run's limits.
	fn brief(&self) -> Brief {
		let pack = compile(&ToolPackRequest::new(SwarmRole::BlueTeam.as_str(), 1, 4));
		Brief {
			label: Cow::Borrowed("audit"),
			instructions: subagent_role_preamble(SwarmRole::BlueTeam, 1, 4, true),
			prompt: self.question(),
			tools: pack.names.iter().map(|name| Cow::Borrowed(*name)).collect(),
			extra_tools: Vec::new(),
			model: None,
			limits: SubagentRunLimits {
				max_turns: MAX_TURNS,
				max_tokens: Some(MAX_TOKENS),
				max_cost_usd: Some(MAX_COST_USD),
			},
		}
	}

	/// Where the report is written, under the workspace: `audits/<date>-<hostname>.md`.
	fn report_path(&self) -> std::path::PathBuf {
		let safe: String = self
			.hostname
			.chars()
			.filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '.')
			.take(64)
			.collect();
		let safe = if safe.is_empty() {
			"host".to_string()
		} else {
			safe
		};
		let mut path = workspace_root();
		path.push("audits");
		path.push(format!("{}-{safe}.md", self.date));
		path
	}

	/// Write the report and answer with its path and its first lines. The report is the run's
	/// final prose when it ended with one, and everything it wrote otherwise.
	fn finished(&self, report: &BriefedReport) -> std::result::Result<String, Error> {
		let report = report.final_report.as_deref().unwrap_or(&report.output);
		let path = self.report_path();
		if let Some(parent) = path.parent() {
			std::fs::create_dir_all(parent)
				.context("the report directory could not be made")?;
		}
		std::fs::write(&path, report).map_err(|error| {
			format!(
				"the report could not be written to {}: {error}",
				path.display()
			)
		})?;
		let mut out = format!("the report is at {} · its first lines\n", path.display());
		for line in report.lines().take(FIRST_LINES) {
			out.push_str(line);
			out.push('\n');
		}
		Ok(out)
	}
}

/// How the audit run is run. The command starts the real one, a briefed run under the tab's
/// session scope; the tests put a fake in its place, so no test reaches a model.
pub(crate) trait AuditRunner: Send + Sync + 'static {
	fn run_audit(
		&self,
		job: AuditJob,
	) -> impl std::future::Future<Output = std::result::Result<String, Error>> + Send;
}

/// The runner a real audit runs on: a briefed run on the specialist's pack, and the report
/// written under the workspace when it ends.
struct RealAudit {
	env: Env,
}

impl AuditRunner for RealAudit {
	async fn run_audit(&self, job: AuditJob) -> std::result::Result<String, Error> {
		let report = run_briefed(job.brief(), &self.env).await;
		job.finished(&report)
	}
}

/// The words after `/audit`: which are layers, and what the rest of the question is. The
/// layers keep the order they were given and carry no repeats.
fn parse(arg: &str) -> (Vec<&'static str>, String) {
	let mut layers = Vec::new();
	let mut asked: Vec<&str> = Vec::new();
	for word in arg.split_whitespace() {
		match LAYERS.iter().find(|layer| layer.eq_ignore_ascii_case(word)) {
			Some(layer) => {
				if !layers.contains(layer) {
					layers.push(layer);
				}
			}
			None => asked.push(word),
		}
	}
	(layers, asked.join(" "))
}

/// `/audit` prints the usage when it is bare, commits its one line when it runs, and starts
/// the job on the real runner.
pub(super) async fn handle_audit_command(tui: &mut dyn FrontEnd, arg: &str) -> Result<()> {
	let arg = arg.trim();
	if arg.is_empty() {
		return tui.commit_system_note("audit", usage_lines());
	}
	// A run with no model to argue with is a card, not a crash: an `Err` out of a slash command
	// is fatal to the terminal. `/redteam` says the same thing its own way.
	let env = match Env::new() {
		Ok(env) => env,
		Err(error) => {
			return tui
				.commit_error(&format!("the audit needs a model to argue with: {error}"));
		}
	};
	let runner = std::sync::Arc::new(RealAudit { env });
	start(tui, arg, &runner).await
}

/// Start the audit: the one line, then the job under the tab's session scope, on whichever
/// runner it is given. The runner rides the job by its `Arc`, because the job outlives the
/// command that started it.
async fn start<R: AuditRunner>(
	tui: &mut dyn FrontEnd,
	arg: &str,
	runner: &std::sync::Arc<R>,
) -> Result<()> {
	let (layers, asked) = parse(arg);
	let job = AuditJob {
		layers,
		asked,
		hostname: hostname(),
		date: date_of_today(),
	};
	tui.commit_system_note("audit", start_lines(&job))?;
	let Some((session, tx)) = job_sink() else {
		return tui.commit_error(
			"no job sink is open for this tab, so the audit has nowhere to report; start it \
			 again from the session itself",
		);
	};
	let interactive_session = current_interactive_session();
	let scope = SessionScope::capture();
	let title = format!("host audit · {}", job.hostname);
	let runner = std::sync::Arc::clone(runner);
	let run = swarm_job_future(
		title,
		async move { runner.run_audit(job).await },
		session,
		interactive_session,
		tx,
	);
	let handle = spawn_with_session_scope(scope, run);
	track_job_handle(handle, interactive_session);
	Ok(())
}

/// The usage, as the card a bare `/audit` commits: what it does, the layers, and the cost.
fn usage_lines() -> Vec<Line<'static>> {
	let body = Style::default().fg(TEXT_BODY);
	let dim = Style::default().fg(TEXT_DIM);
	vec![
		Line::from(Span::styled("usage: /audit [layer…] [question]", body)),
		Line::from(Span::styled(
			"starts the blue_team specialist as a background job: it reads this machine, and \
			 what it reads goes to the model on this tab, so a local model keeps it here",
			dim,
		)),
		Line::from(Span::styled(format!("layers: {}", LAYERS.join(" ")), body)),
		Line::from(Span::styled(
			"the layers named are where the run starts; none named is the standing look. \
			 Anything else after the layers is the question it answers",
			dim,
		)),
		Line::from(Span::styled(
			format!(
				"it costs at most ${MAX_COST_USD:.2} in {MAX_TURNS} turns; the report lands \
				 in audits/<date>-<hostname>.md"
			),
			dim,
		)),
		Line::from(Span::styled(
			"the machine tells on itself: no run of the audit calls a machine clean",
			dim,
		)),
	]
}

/// The one line the run commits when it starts, as the card's rows: that it reads this
/// machine, where what it reads goes, and what it costs at most.
fn start_lines(job: &AuditJob) -> Vec<Line<'static>> {
	let body = Style::default().fg(TEXT_BODY);
	let dim = Style::default().fg(TEXT_DIM);
	vec![
		Line::from(Span::styled(
			"reading this machine for what should not be running, listening or starting on \
			 its own; what it reads goes to the model on this tab, so a local model keeps it \
			 here",
			body,
		)),
		Line::from(Span::styled(job.started_at(), dim)),
		Line::from(Span::styled(
			format!(
				"at most ${MAX_COST_USD:.2} in {MAX_TURNS} turns · the report lands in \
				 audits/{}-{}.md",
				job.date, job.hostname
			),
			dim,
		)),
	]
}

/// The machine's own name, as `/etc/hostname` has it.
fn hostname() -> String {
	std::fs::read_to_string("/etc/hostname")
		.map(|text| text.trim().to_string())
		.unwrap_or_default()
}

/// The day of the run, as a report file name carries it.
fn date_of_today() -> String {
	let now = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0);
	let (year, month, day) = civil_from_days(now.div_euclid(86_400));
	format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests;
