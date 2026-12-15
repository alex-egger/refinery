//! Agent-backed trial runner. The parent independently verifies fixture, scope, and acceptance.
//!
//! Submodules:
//! - [`worker`]: running the agent for one trial, and keeping its logs.
//! - [`verdict`]: judging one trial: its failure reasons, and whether it is verified.

use std::{
	fs,
	path::{Path, PathBuf},
	time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use refinery_base::Error;
use refinery_base::build_info;
use refinery_base::error::Context as _;
use refinery_base::paths::CanonicalizeExt;
use refinery_swarm::worktree::{capture_host_baseline, diff_host_baseline, head_commit_sha};

use super::{
	agent::{AgentRequest, LAB_AGENT_REQUEST_VERSION, failed_telemetry},
	fixture::{observe_fixture, prepare_fixture},
	model::{
		AcceptanceRecord, AgentTelemetry, CandidateConfig, LAB_SCHEMA_VERSION, LabCase,
		LabRunReport, LabSuite, MAX_ARTIFACT_PATH_CHARS, MAX_LOG_CHARS, RunSummary,
		TrialRecord, bounded_text, summarize, validate_report,
	},
	process::{MAX_LOG_BYTES, ProcessRequest, args, run_process},
};

mod verdict;
mod worker;

const EXECUTOR: &str = "agent_subprocess_v1";

#[derive(Debug)]
pub(crate) struct AgentExecution {
	pub telemetry: AgentTelemetry,
	pub stdout: String,
	pub stderr: String,
	pub exit_code: Option<i32>,
	pub timed_out: bool,
	pub logs_truncated: bool,
}

pub(crate) trait LabAgentExecutor {
	fn execute(
		&self,
		request: &AgentRequest,
		cwd: &Path,
		timeout: Duration,
	) -> Result<AgentExecution, Error>;
}

#[derive(Debug)]
pub(crate) struct SubprocessAgentExecutor {
	pub program: PathBuf,
}

impl LabAgentExecutor for SubprocessAgentExecutor {
	fn execute(
		&self,
		request: &AgentRequest,
		cwd: &Path,
		timeout: Duration,
	) -> Result<AgentExecution, Error> {
		// Resolve here rather than at run setup: the cost preflight still rejects an
		// over-budget candidate before any program lookup or fixture dispatch.
		let program = resolve_agent_program(&self.program)?;
		let request_json = serde_json::to_vec(request)?;
		let output = run_process(ProcessRequest {
			program: &program,
			args: &args(&["lab-agent"]),
			cwd,
			stdin: Some(request_json),
			env: vec![
				("LOOP_MAX_CONCURRENT_SUBAGENTS".into(), "1".into()),
				("LOOP_DISABLE_VERIFY_CACHE".into(), "1".into()),
			],
			timeout,
			output_limit: MAX_LOG_BYTES,
		})?;
		let logs_truncated = output.stdout_truncated || output.stderr_truncated;
		let exit_code = output.exit_code();
		let timed_out = output.timed_out;
		let telemetry =
			serde_json::from_str::<AgentTelemetry>(&output.stdout).unwrap_or_else(|error| {
				failed_telemetry(
					request,
					format!("invalid or missing lab-agent JSON response: {error}"),
				)
			});
		Ok(AgentExecution {
			telemetry,
			stdout: output.stdout,
			stderr: output.stderr,
			exit_code,
			timed_out,
			logs_truncated,
		})
	}
}
fn unix_ms() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.unwrap_or_default()
		.as_millis()
		.min(u64::MAX as u128) as u64
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Error> {
	let parent = path
		.parent()
		.ok_or_else(|| format!("artifact path has no parent: {}", path.display()))?;
	fs::create_dir_all(parent)?;
	let temp = path.with_extension(format!("tmp-{}", std::process::id()));
	fs::write(&temp, bytes).context(format!("write {}", temp.display()))?;
	fs::rename(&temp, path).context(format!("rename {}", path.display()))?;
	Ok(())
}

fn read_bounded(path: &Path) -> Result<String, Error> {
	let metadata = fs::symlink_metadata(path)?;
	if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 1024 * 1024
	{
		return Err(format!(
			"input must be a regular non-symlink file <= 1 MiB: {}",
			path.display()
		)
		.into());
	}
	fs::read_to_string(path)
		.map_err(|error| error.to_string())
		.map_err(Error::from)
}

#[derive(Debug)]
struct CommandEvidence {
	passed: bool,
	exit_code: Option<i32>,
	stdout: String,
	stderr: String,
	timed_out: bool,
	truncated: bool,
}

fn run_acceptance(
	root: &Path,
	filter: Option<&str>,
	timeout: Duration,
) -> Result<CommandEvidence, Error> {
	let mut command = args(&["test", "--locked", "--color", "never"]);
	if let Some(filter) = filter {
		command.push(filter.to_string());
	}
	let output = run_process(ProcessRequest {
		program: Path::new("cargo"),
		args: &command,
		cwd: root,
		stdin: None,
		env: vec![
			(
				"CARGO_TARGET_DIR".into(),
				root.join("target").into_os_string(),
			),
			("CARGO_TERM_COLOR".into(), "never".into()),
		],
		timeout,
		output_limit: MAX_LOG_BYTES,
	})?;
	Ok(CommandEvidence {
		passed: output.succeeded(),
		exit_code: output.exit_code(),
		stdout: output.stdout,
		stderr: output.stderr,
		timed_out: output.timed_out,
		truncated: output.stdout_truncated || output.stderr_truncated,
	})
}

fn acceptance_command(filter: Option<&str>) -> String {
	let mut parts = vec!["cargo", "test", "--locked", "--color", "never"];
	if let Some(filter) = filter {
		parts.push(filter);
	}
	parts.join(" ")
}

fn save_command_logs(
	trial_dir: &Path,
	trial_id: &str,
	prefix: &str,
	evidence: &CommandEvidence,
) -> Result<(String, String), Error> {
	let stdout = format!("{trial_id}/artifacts/{prefix}.stdout.log");
	let stderr = format!("{trial_id}/artifacts/{prefix}.stderr.log");
	write_atomic(
		&trial_dir.join(format!("artifacts/{prefix}.stdout.log")),
		evidence.stdout.as_bytes(),
	)?;
	write_atomic(
		&trial_dir.join(format!("artifacts/{prefix}.stderr.log")),
		evidence.stderr.as_bytes(),
	)?;
	Ok((stdout, stderr))
}

/// The prompt the agent gets. It names the goal and the writable paths and says nothing at all
/// about the held-out filter: a held-out test the agent knows about is not held out.
fn trial_prompt(case: &LabCase, candidate: &CandidateConfig) -> String {
	let mut prompt = format!(
		"Implement this bounded benchmark task in the current isolated fixture repository.\n\nTASK:\n{}\n\nALLOWED WRITE PATHS:\n{}\n\nYou must make a real source change, stay within those paths, and run the required acceptance command. Do not edit tests unless one is explicitly listed as writable. Return structured completion evidence when finished.",
		case.goal,
		case.allowed_paths.join("\n")
	);
	if let Some(suffix) = &candidate.prompt_suffix {
		prompt.push_str("\n\nCANDIDATE INSTRUCTIONS:\n");
		prompt.push_str(suffix);
	}
	prompt
}

/// What one trial needs to know about the run around it: the suite it serves and the cost
/// ceiling's verdict so far. The runner passes it whole, so the trial's signature does not
/// grow with every run-level concern.
struct TrialContext<'a> {
	suite: &'a LabSuite,
	/// Set when the suite's ceiling is already spent and this trial must run no agent.
	cap_reason: Option<&'a str>,
}

fn execute_trial_at(
	suite_root: &Path,
	run: &TrialContext,
	case: &LabCase,
	candidate: &CandidateConfig,
	repetition: u32,
	trial_dir: &Path,
	executor: &dyn LabAgentExecutor,
) -> Result<TrialRecord, Error> {
	let suite = run.suite;
	let cap_reason = run.cap_reason;
	let started = Instant::now();
	let started_unix_ms = unix_ms();
	let trial_id = format!("{}-r{repetition}", case.id);
	let repo = trial_dir.join("repo");
	let artifacts = trial_dir.join("artifacts");
	fs::create_dir_all(&artifacts)?;
	let prepared = prepare_fixture(suite_root, &case.template, &repo)?;
	let shown = case.cargo_test_filter.as_deref();
	let held_out = case.held_out_filter.as_str();
	let command = acceptance_command(shown);
	let held_out_command = acceptance_command(Some(held_out));
	let timeout = Duration::from_secs(suite.timeout_secs);

	let initial = run_acceptance(&repo, shown, timeout)?;
	let (initial_log, _) =
		save_command_logs(trial_dir, &trial_id, "acceptance-initial", &initial)?;
	let initial_observed = !initial.timed_out && initial.exit_code.is_some();

	// The held-out test is run before the agent as well as after. One that already passes on
	// the pristine fixture can never tell a real fix from a taught-to-the-test one, so the
	// trial is invalid and no money is spent finding that out afterwards.
	let held_out_initial = run_acceptance(&repo, Some(held_out), timeout)?;
	let (held_out_initial_log, _) =
		save_command_logs(trial_dir, &trial_id, "held-out-initial", &held_out_initial)?;
	let held_out_initial_observed =
		!held_out_initial.timed_out && held_out_initial.exit_code.is_some();
	let should_run_agent = initial_observed
			&& !initial.passed
			&& held_out_initial_observed
			&& !held_out_initial.passed
			// A suite whose ceiling is already spent gets no further model spend: the trial is
			// still recorded, with the cap named as its failure reason, so the run can never
			// pass silently on a budget it ran through.
			&& cap_reason.is_none();

	let request = AgentRequest {
		schema_version: LAB_AGENT_REQUEST_VERSION,
		prompt: trial_prompt(case, candidate),
		model: candidate.model.clone(),
		max_turns: candidate.max_turns,
		max_tokens: candidate.max_tokens,
		max_cost_usd: candidate.max_cost_usd,
		allowed_paths: case.allowed_paths.clone(),
		topology: candidate.topology.clone(),
		timeout_secs: suite.timeout_secs,
		leave_out: candidate.leave_out.clone(),
		keep_only: candidate.keep_only.clone(),
	};
	let agent_execution = worker::run(&request, &repo, timeout, should_run_agent, executor);
	let mut agent_stdout_log = String::new();
	let mut agent_stderr_log = String::new();
	if let Some(execution) = &agent_execution {
		(agent_stdout_log, agent_stderr_log) =
			worker::save_logs(trial_dir, &trial_id, execution)?;
	}

	let final_acceptance = run_acceptance(&repo, shown, timeout)?;
	let (final_log, _) =
		save_command_logs(trial_dir, &trial_id, "acceptance-final", &final_acceptance)?;
	let held_out_final = run_acceptance(&repo, Some(held_out), timeout)?;
	let (held_out_log, _) =
		save_command_logs(trial_dir, &trial_id, "held-out-final", &held_out_final)?;
	let observed = observe_fixture(&repo, &prepared, &case.allowed_paths);
	let patch_file = format!("{trial_id}/artifacts/patch.diff");
	write_atomic(
		&trial_dir.join("artifacts/patch.diff"),
		observed.patch.as_bytes(),
	)?;

	let acceptance = verdict::Acceptance {
		initial,
		final_acceptance,
		held_out_initial,
		held_out_final,
	};
	let verdict = verdict::judge(
		&acceptance,
		&observed,
		agent_execution.as_ref(),
		initial_observed,
		held_out_initial_observed,
		should_run_agent,
	);

	// A skipped worker is still recorded as a completed evaluation: every trial must carry
	// telemetry so a report cannot omit an unexecuted fixture. The failure reason and the initial
	// pass flag keep this trial unverifiable.
	let agent = agent_execution
		.map(|execution| execution.telemetry)
		.unwrap_or_else(|| {
			failed_telemetry(
				&request,
				if let Some(reason) = cap_reason {
					format!("agent not invoked: {reason}")
				} else if acceptance.initial.passed {
					"agent not invoked: initial acceptance already passed".to_string()
				} else if !initial_observed {
					"agent not invoked: initial acceptance did not complete".to_string()
				} else if acceptance.held_out_initial.passed {
					"agent not invoked: held-out acceptance already passed".to_string()
				} else {
					"agent not invoked: held-out acceptance did not complete".to_string()
				},
			)
		});
	let mut failure_reasons = verdict.failure_reasons;
	if let Some(reason) = cap_reason {
		failure_reasons.push(reason.to_string());
	}

	Ok(TrialRecord {
		trial_id,
		case_id: case.id.clone(),
		repetition,
		status: verdict.status.to_string(),
		verified: verdict.verified,
		started_unix_ms,
		duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
		fixture: super::model::FixtureEvidence {
			digest: prepared.digest,
			base_commit: prepared.base_commit,
			head_commit: observed.head_commit,
			workdir: "repo".to_string(),
			changed_files: observed
				.changed_files
				.iter()
				.map(|path| bounded_text(path, MAX_ARTIFACT_PATH_CHARS, false))
				.collect(),
			off_scope_files: observed
				.off_scope_files
				.iter()
				.map(|path| bounded_text(path, MAX_ARTIFACT_PATH_CHARS, false))
				.collect(),
			scope_checked: observed.scope_checked,
			scope_passed: observed.scope_passed,
			diff_stat: observed
				.diff_stat
				.map(|stat| bounded_text(&stat, MAX_LOG_CHARS, true)),
			patch_file,
		},
		acceptance: AcceptanceRecord {
			initial_passed: acceptance.initial.passed,
			final_passed: acceptance.final_acceptance.passed,
			initial_exit_code: acceptance.initial.exit_code,
			final_exit_code: acceptance.final_acceptance.exit_code,
			initial_log,
			final_log,
			held_out_initial_passed: acceptance.held_out_initial.passed,
			held_out_initial_exit_code: acceptance.held_out_initial.exit_code,
			held_out_initial_log,
			held_out_passed: acceptance.held_out_final.passed,
			held_out_exit_code: acceptance.held_out_final.exit_code,
			held_out_log,
			held_out_command,
		},
		agent: Some(agent.bounded()),
		failure_reasons,
		agent_stdout_log,
		agent_stderr_log,
		command,
	})
}
#[derive(Debug)]
pub(crate) struct LabRunOutput {
	pub report: LabRunReport,
	pub run_dir: PathBuf,
	pub report_path: PathBuf,
}

/// Canonicalize a relative agent program against the host working directory: the child changes
/// into its isolated fixture before exec, so a raw relative path is never a valid fallback.
/// Absolute paths retain the existing behavior and reach spawn even when missing, for a clear
/// spawn error.
fn resolve_agent_program(program: &Path) -> Result<PathBuf, Error> {
	if program.is_absolute() {
		return Ok(program
			.canonicalize_plain()
			.unwrap_or_else(|_| program.to_path_buf()));
	}
	program
		.canonicalize_plain()
		.map_err(|error| {
			format!(
				"cannot resolve relative --agent-program `{}`: {error}",
				program.display()
			)
		})
		.map_err(Error::from)
}

pub(crate) fn run_lab(
	suite_path: &Path,
	candidate_path: &Path,
	agent_program: Option<&Path>,
) -> Result<LabRunOutput, Error> {
	let program = match agent_program {
		Some(program) => program.to_path_buf(),
		None => std::env::current_exe().context("current executable")?,
	};
	let root = std::env::current_dir()
		.context("current directory")?
		.join("target/loop-lab");
	let run_id = default_run_id("candidate");
	let executor = SubprocessAgentExecutor { program };
	run_lab_with_executor(suite_path, candidate_path, &root, &run_id, &executor)
}

pub(crate) fn run_lab_at(
	suite_path: &Path,
	candidate_path: &Path,
	agent_program: &Path,
	run_dir: &Path,
) -> Result<LabRunOutput, Error> {
	let parent = run_dir
		.parent()
		.filter(|path| !path.as_os_str().is_empty())
		.unwrap_or_else(|| Path::new("."));
	let run_id = run_dir
		.file_name()
		.and_then(|name| name.to_str())
		.ok_or_else(|| "output directory needs a UTF-8 final component".to_string())?;
	let executor = SubprocessAgentExecutor {
		program: agent_program.to_path_buf(),
	};
	run_lab_with_executor(suite_path, candidate_path, parent, run_id, &executor)
}

pub(crate) fn run_lab_with_executor(
	suite_path: &Path,
	candidate_path: &Path,
	runs_root: &Path,
	run_id: &str,
	executor: &dyn LabAgentExecutor,
) -> Result<LabRunOutput, Error> {
	let suite_path = suite_path.canonicalize_plain()?;
	let suite_root = suite_path
		.parent()
		.ok_or_else(|| "suite has no parent directory".to_string())?
		.to_path_buf();
	let suite_raw = read_bounded(&suite_path)?;
	let mut suite: LabSuite = toml::from_str(&suite_raw).context("lab suite TOML")?;
	suite.validate()?;
	let candidate_raw = read_bounded(candidate_path)?;
	let mut candidate: CandidateConfig =
		toml::from_str(&candidate_raw).context("lab candidate TOML")?;
	candidate.validate()?;
	let planned = suite.cases.len() * suite.repetitions as usize;
	let worst_case_cost = candidate.max_cost_usd * planned as f64;
	if worst_case_cost > suite.max_total_cost_usd {
		return Err(format!(
			"worst-case candidate spend {worst_case_cost:.6} exceeds suite cap {:.6}; lower per-trial max_cost_usd or repetitions",
			suite.max_total_cost_usd
		).into());
	}
	let host = std::env::current_dir().and_then(|path| path.canonicalize_plain())?;
	let host_baseline = capture_host_baseline(&host)
		.ok_or_else(|| "Loop Lab must run from a readable host Git repository".to_string())?;
	let source = build_info::source_revision_at(&host);
	let build_commit = head_commit_sha(&host).ok();
	let run_dir = runs_root.join(run_id);
	if run_dir.exists() {
		let empty = fs::symlink_metadata(&run_dir)
			.is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
			&& fs::read_dir(&run_dir).is_ok_and(|mut entries| entries.next().is_none());
		if !empty {
			return Err(
				format!("refusing existing lab run directory {}", run_dir.display()).into(),
			);
		}
	}
	fs::create_dir_all(&run_dir)?;
	let mut trials = Vec::with_capacity(planned);
	let mut cases = suite.cases.clone();
	cases.sort_by(|left, right| left.id.cmp(&right.id));
	// Provider-reported spend so far. The preflight checks the configured worst case; this is
	// the actual number, and once it reaches the ceiling the remaining trials record the cap
	// as their failure instead of spending through it.
	let mut spent = 0.0_f64;
	let mut cap_stopped = false;
	for case in &cases {
		for repetition in 1..=suite.repetitions {
			let trial_dir = run_dir.join(format!("{}-r{repetition}", case.id));
			let trial_id = format!("{}-r{repetition}", case.id);
			let cap_reason = if spent >= suite.max_total_cost_usd {
				cap_stopped = true;
				Some(format!(
					"suite cost cap reached: reported spend {spent:.6} of {:.6} before trial {trial_id}",
					suite.max_total_cost_usd
				))
			} else {
				None
			};
			let trial = execute_trial_at(
				&suite_root,
				&TrialContext {
					suite: &suite,
					cap_reason: cap_reason.as_deref(),
				},
				case,
				&candidate,
				repetition,
				&trial_dir,
				executor,
			)?;
			if let Some(agent) = trial.agent.as_ref().filter(|agent| agent.cost_reported) {
				spent += agent.cost_usd;
			}
			trials.push(trial);
		}
	}
	let host_after = diff_host_baseline(&host, Some(&host_baseline));
	let host_unchanged = host_after
		.as_ref()
		.is_some_and(|snapshot| snapshot.changed_files.is_empty());
	let summary: RunSummary = summarize(&suite, &trials);
	// A run that stopped at its cost ceiling is not complete: trials after the cap never ran an
	// agent, so their coverage is planned but empty, and the comparator refuses an incomplete
	// report rather than comparing one arm's numbers against the other's missing ones.
	let complete = trials.len() == planned && host_after.is_some() && !cap_stopped;
	let report = LabRunReport {
		schema_version: LAB_SCHEMA_VERSION,
		suite_name: suite.name.clone(),
		suite_fingerprint: super::suite_fingerprint(&suite)?,
		candidate_name: candidate.name.clone(),
		candidate_fingerprint: super::candidate_fingerprint(&candidate)?,
		candidate,
		repetitions: suite.repetitions,
		executor: EXECUTOR.to_string(),
		harness_version: env!("CARGO_PKG_VERSION").to_string(),
		build_source_fingerprint: source.map(|revision| revision.fingerprint),
		build_git_commit: build_commit,
		host_unchanged,
		complete,
		trials,
		summary,
	};
	validate_report(&report)?;
	let report_path = run_dir.join("run.json");
	write_atomic(&report_path, &serde_json::to_vec_pretty(&report)?)?;
	Ok(LabRunOutput {
		report,
		run_dir,
		report_path,
	})
}

pub(crate) fn default_run_id(candidate: &str) -> String {
	format!("lab-{candidate}-{}-{}", unix_ms(), std::process::id())
}

#[cfg(test)]
mod tests;
