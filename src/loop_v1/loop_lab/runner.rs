//! Agent-backed trial runner. The parent independently verifies fixture, scope, and acceptance.

use std::{
	fs,
	path::{Path, PathBuf},
	time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::loop_v1::paths::CanonicalizeExt;
use crate::loop_v1::{
	build_info,
	swarm::worktree::{capture_host_baseline, diff_host_baseline, head_commit_sha},
};

use super::{
	agent::{AgentRequest, LAB_AGENT_REQUEST_VERSION, failed_telemetry},
	fixture::{observe_fixture, prepare_fixture},
	model::{
		AcceptanceRecord, AgentTelemetry, CandidateConfig, LabCase, LabRunReport, LabSuite,
		RunSummary, TrialRecord, summarize, validate_report,
	},
	process::{MAX_LOG_BYTES, ProcessRequest, args, run_process},
};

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
	) -> Result<AgentExecution, String>;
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
	) -> Result<AgentExecution, String> {
		// Resolve here rather than at run setup: the cost preflight still rejects an
		// over-budget candidate before any program lookup or fixture dispatch.
		let program = resolve_agent_program(&self.program)?;
		let request_json = serde_json::to_vec(request).map_err(|error| error.to_string())?;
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

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
	let parent = path
		.parent()
		.ok_or_else(|| format!("artifact path has no parent: {}", path.display()))?;
	fs::create_dir_all(parent).map_err(|error| error.to_string())?;
	let temp = path.with_extension(format!("tmp-{}", std::process::id()));
	fs::write(&temp, bytes).map_err(|error| format!("write {}: {error}", temp.display()))?;
	fs::rename(&temp, path).map_err(|error| format!("rename {}: {error}", path.display()))?;
	Ok(())
}

fn read_bounded(path: &Path) -> Result<String, String> {
	let metadata = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
	if !metadata.is_file() || metadata.file_type().is_symlink() || metadata.len() > 1024 * 1024
	{
		return Err(format!(
			"input must be a regular non-symlink file <= 1 MiB: {}",
			path.display()
		));
	}
	fs::read_to_string(path).map_err(|error| error.to_string())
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
	case: &LabCase,
	timeout: Duration,
) -> Result<CommandEvidence, String> {
	let mut command = args(&["test", "--locked", "--color", "never"]);
	if let Some(filter) = &case.cargo_test_filter {
		command.push(filter.clone());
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

fn acceptance_command(case: &LabCase) -> String {
	let mut parts = vec!["cargo", "test", "--locked", "--color", "never"];
	if let Some(filter) = &case.cargo_test_filter {
		parts.push(filter);
	}
	parts.join(" ")
}

fn save_command_logs(
	trial_dir: &Path,
	trial_id: &str,
	prefix: &str,
	evidence: &CommandEvidence,
) -> Result<(String, String), String> {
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

#[allow(clippy::too_many_arguments)]
fn execute_trial_at(
	suite_root: &Path,
	suite: &LabSuite,
	case: &LabCase,
	candidate: &CandidateConfig,
	repetition: u32,
	trial_dir: &Path,
	executor: &dyn LabAgentExecutor,
) -> Result<TrialRecord, String> {
	let started = Instant::now();
	let started_unix_ms = unix_ms();
	let trial_id = format!("{}-r{repetition}", case.id);
	let repo = trial_dir.join("repo");
	let artifacts = trial_dir.join("artifacts");
	fs::create_dir_all(&artifacts).map_err(|error| error.to_string())?;
	let prepared = prepare_fixture(suite_root, &case.template, &repo)?;
	let command = acceptance_command(case);
	let timeout = Duration::from_secs(suite.timeout_secs);
	let initial = run_acceptance(&repo, case, timeout)?;
	let (initial_log, _) =
		save_command_logs(trial_dir, &trial_id, "acceptance-initial", &initial)?;
	let initial_observed = !initial.timed_out && initial.exit_code.is_some();
	let should_run_agent = initial_observed && !initial.passed;

	let request = AgentRequest {
		schema_version: LAB_AGENT_REQUEST_VERSION,
		prompt: trial_prompt(case, candidate),
		model: candidate.model.clone(),
		max_turns: candidate.max_turns,
		max_tokens: candidate.max_tokens,
		max_cost_usd: candidate.max_cost_usd,
		allowed_paths: case.allowed_paths.clone(),
	};
	let agent_execution = if should_run_agent {
		match executor.execute(&request, &repo, timeout) {
			Ok(execution) => Some(execution),
			Err(error) => Some(AgentExecution {
				telemetry: failed_telemetry(&request, error),
				stdout: String::new(),
				stderr: String::new(),
				exit_code: None,
				timed_out: false,
				logs_truncated: false,
			}),
		}
	} else {
		None
	};
	let mut agent_stdout_log = String::new();
	let mut agent_stderr_log = String::new();
	if let Some(execution) = &agent_execution {
		agent_stdout_log = format!("{trial_id}/artifacts/{trial_id}.agent.stdout.log");
		agent_stderr_log = format!("{trial_id}/artifacts/{trial_id}.agent.stderr.log");
		write_atomic(
			&trial_dir.join(format!("artifacts/{trial_id}.agent.stdout.log")),
			execution.stdout.as_bytes(),
		)?;
		write_atomic(
			&trial_dir.join(format!("artifacts/{trial_id}.agent.stderr.log")),
			execution.stderr.as_bytes(),
		)?;
	}
	let final_acceptance = run_acceptance(&repo, case, timeout)?;
	let (final_log, _) =
		save_command_logs(trial_dir, &trial_id, "acceptance-final", &final_acceptance)?;
	let observed = observe_fixture(&repo, &prepared, &case.allowed_paths);
	let patch_file = format!("{trial_id}/artifacts/patch.diff");
	write_atomic(
		&trial_dir.join("artifacts/patch.diff"),
		observed.patch.as_bytes(),
	)?;

	let mut failure_reasons = Vec::new();
	if !initial_observed {
		failure_reasons
			.push("initial acceptance timed out or did not return an exit code".to_string());
	} else if initial.passed {
		failure_reasons.push("invalid fixture: initial acceptance already passed".to_string());
	}
	if let Some(execution) = &agent_execution {
		if execution.timed_out {
			failure_reasons.push("agent subprocess timed out".to_string());
		}
		if execution.exit_code != Some(0) {
			failure_reasons.push(format!(
				"agent subprocess exit code: {:?}",
				execution.exit_code
			));
		}
		if !execution.telemetry.completed() {
			failure_reasons.push("agent did not report structured completion".to_string());
		}
		if let Some(error) = &execution.telemetry.error {
			failure_reasons.push(format!("agent error: {error}"));
		}
		if execution.logs_truncated {
			failure_reasons.push("agent logs exceeded the bounded artifact limit".to_string());
		}
	} else if should_run_agent {
		failure_reasons.push("agent execution was not observed".to_string());
	}
	if !observed.scope_passed {
		failure_reasons.push(format!(
			"off-scope changes: {}",
			observed.off_scope_files.join(", ")
		));
	}
	failure_reasons.extend(observed.unsafe_changes.clone());
	if should_run_agent && observed.changed_files.is_empty() {
		failure_reasons.push("agent produced no source changes".to_string());
	}
	if final_acceptance.timed_out {
		failure_reasons.push("final acceptance timed out".to_string());
	} else if !final_acceptance.passed {
		failure_reasons.push("final acceptance did not pass".to_string());
	}
	if initial.truncated || final_acceptance.truncated {
		failure_reasons
			.push("acceptance logs exceeded the bounded artifact limit".to_string());
	}

	let agent_completed = agent_execution.as_ref().is_some_and(|execution| {
		execution.exit_code == Some(0)
			&& !execution.timed_out
			&& execution.telemetry.completed()
	});
	failure_reasons.extend(observed.snapshot_errors.iter().cloned());
	if observed.patch_truncated {
		failure_reasons.push("patch artifact was truncated".to_string());
	}
	let verified = initial_observed
		&& !initial.passed
		&& final_acceptance.passed
		&& observed.scope_passed
		&& observed.unsafe_changes.is_empty()
		&& !observed.changed_files.is_empty()
		&& observed.snapshot_errors.is_empty()
		&& !observed.patch_truncated
		&& agent_completed;
	let status = if verified {
		"verified"
	} else if initial.passed || !initial_observed {
		"invalid_fixture"
	} else if !observed.scope_passed {
		"scope_violation"
	} else if !agent_completed {
		"agent_failed"
	} else {
		"unverified"
	};
	// A skipped worker is still recorded as a completed evaluation: every trial must carry
	// telemetry so a report cannot omit an unexecuted fixture. The failure reason and the initial
	// pass flag keep this trial unverifiable.
	let agent = agent_execution
		.map(|execution| execution.telemetry)
		.unwrap_or_else(|| {
			failed_telemetry(
				&request,
				if initial.passed {
					"agent not invoked: initial acceptance already passed".to_string()
				} else {
					"agent not invoked: initial acceptance did not complete".to_string()
				},
			)
		});
	Ok(TrialRecord {
		trial_id,
		case_id: case.id.clone(),
		repetition,
		status: status.to_string(),
		verified,
		started_unix_ms,
		duration_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
		fixture: super::model::FixtureEvidence {
			digest: prepared.digest,
			base_commit: prepared.base_commit,
			head_commit: observed.head_commit,
			workdir: "repo".to_string(),
			changed_files: observed.changed_files,
			off_scope_files: observed.off_scope_files,
			scope_checked: observed.scope_checked,
			scope_passed: observed.scope_passed,
			diff_stat: observed.diff_stat,
			patch_file,
		},
		acceptance: AcceptanceRecord {
			initial_passed: initial.passed,
			final_passed: final_acceptance.passed,
			initial_exit_code: initial.exit_code,
			final_exit_code: final_acceptance.exit_code,
			initial_log,
			final_log,
		},
		agent: Some(agent),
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
fn resolve_agent_program(program: &Path) -> Result<PathBuf, String> {
	if program.is_absolute() {
		return Ok(program
			.canonicalize_plain()
			.unwrap_or_else(|_| program.to_path_buf()));
	}
	program.canonicalize_plain().map_err(|error| {
		format!(
			"cannot resolve relative --agent-program `{}`: {error}",
			program.display()
		)
	})
}

pub(crate) fn run_lab(
	suite_path: &Path,
	candidate_path: &Path,
	agent_program: Option<&Path>,
) -> Result<LabRunOutput, String> {
	let program = match agent_program {
		Some(program) => program.to_path_buf(),
		None => {
			std::env::current_exe().map_err(|error| format!("current executable: {error}"))?
		}
	};
	let root = std::env::current_dir()
		.map_err(|error| format!("current directory: {error}"))?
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
) -> Result<LabRunOutput, String> {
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
) -> Result<LabRunOutput, String> {
	let suite_path = suite_path
		.canonicalize_plain()
		.map_err(|error| error.to_string())?;
	let suite_root = suite_path
		.parent()
		.ok_or_else(|| "suite has no parent directory".to_string())?
		.to_path_buf();
	let suite_raw = read_bounded(&suite_path)?;
	let mut suite: LabSuite =
		toml::from_str(&suite_raw).map_err(|error| format!("lab suite TOML: {error}"))?;
	suite.validate()?;
	let candidate_raw = read_bounded(candidate_path)?;
	let mut candidate: CandidateConfig = toml::from_str(&candidate_raw)
		.map_err(|error| format!("lab candidate TOML: {error}"))?;
	candidate.validate()?;
	let planned = suite.cases.len() * suite.repetitions as usize;
	let worst_case_cost = candidate.max_cost_usd * planned as f64;
	if worst_case_cost > suite.max_total_cost_usd {
		return Err(format!(
			"worst-case candidate spend {worst_case_cost:.6} exceeds suite cap {:.6}; lower per-trial max_cost_usd or repetitions",
			suite.max_total_cost_usd
		));
	}
	let host = std::env::current_dir()
		.and_then(|path| path.canonicalize_plain())
		.map_err(|error| error.to_string())?;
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
			return Err(format!(
				"refusing existing lab run directory {}",
				run_dir.display()
			));
		}
	}
	fs::create_dir_all(&run_dir).map_err(|error| error.to_string())?;
	let mut trials = Vec::with_capacity(planned);
	let mut cases = suite.cases.clone();
	cases.sort_by(|left, right| left.id.cmp(&right.id));
	for case in &cases {
		for repetition in 1..=suite.repetitions {
			let trial_dir = run_dir.join(format!("{}-r{repetition}", case.id));
			let trial = execute_trial_at(
				&suite_root,
				&suite,
				case,
				&candidate,
				repetition,
				&trial_dir,
				executor,
			)?;
			trials.push(trial);
		}
	}
	let host_after = diff_host_baseline(&host, Some(&host_baseline));
	let host_unchanged = host_after
		.as_ref()
		.is_some_and(|snapshot| snapshot.changed_files.is_empty());
	let summary: RunSummary = summarize(&suite, &trials);
	let complete = trials.len() == planned && host_after.is_some();
	let report = LabRunReport {
		schema_version: 1,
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
	write_atomic(
		&report_path,
		&serde_json::to_vec_pretty(&report).map_err(|error| error.to_string())?,
	)?;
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
mod tests {
	use std::io::Write;
	use std::sync::atomic::{AtomicUsize, Ordering};

	use super::*;

	static NEXT: AtomicUsize = AtomicUsize::new(1);

	fn temp_root() -> PathBuf {
		let root = std::env::temp_dir().join(format!(
			"loop-lab-runner-test-{}-{}",
			std::process::id(),
			NEXT.fetch_add(1, Ordering::Relaxed)
		));
		let _ = fs::remove_dir_all(&root);
		fs::create_dir_all(&root).unwrap();
		root
	}

	struct FakeAgent {
		off_scope: bool,
	}

	impl LabAgentExecutor for FakeAgent {
		fn execute(
			&self,
			request: &AgentRequest,
			cwd: &Path,
			_timeout: Duration,
		) -> Result<AgentExecution, String> {
			let source =
				std::fs::read_to_string(cwd.join("src/lib.rs")).expect("fixture source");
			let source = source.replace("value\n}", "value + 1\n}").replace(
				"value.to_string()",
				"value.trim().split_whitespace().collect::<Vec<_>>().join(\" \").to_lowercase()",
			);
			std::fs::write(cwd.join("src/lib.rs"), source).expect("write fake patch");
			if self.off_scope {
				std::fs::OpenOptions::new()
					.append(true)
					.open(cwd.join("Cargo.toml"))
					.expect("open manifest")
					.write_all(b"\n# off scope\n")
					.expect("write off scope");
			}
			Ok(AgentExecution {
				telemetry: AgentTelemetry {
					status: "completed".to_string(),
					model: "tencent/hy4-flash".to_string(),
					output: "fake patch".to_string(),
					error: None,
					turns_used: 1,
					max_turns: request.max_turns,
					tokens_used: 100,
					prompt_tokens: Some(80),
					completion_tokens: Some(20),
					cached_tokens: 0,
					cost_usd: 0.01,
					cost_reported: true,
					retries: 0,
					budget_exhausted: None,
					structured_status: Some("complete".to_string()),
					stop_reason: Some("completed".to_string()),
					elapsed_ms: 1,
				},
				stdout: "fake".to_string(),
				stderr: String::new(),
				exit_code: Some(0),
				timed_out: false,
				logs_truncated: false,
			})
		}
	}

	fn write_suite(root: &Path, normalize: bool) -> (PathBuf, PathBuf, PathBuf) {
		let manifest = env!("CARGO_MANIFEST_DIR");
		let fixture = if normalize {
			"normalize-title"
		} else {
			"arithmetic"
		};
		let source = Path::new(manifest)
			.join("benchmarks/loop-lab/fixtures")
			.join(fixture);
		let suite_root = root.join("suite");
		fs::create_dir_all(&suite_root).unwrap();
		fs::create_dir_all(suite_root.join("fixtures")).unwrap();
		let destination = suite_root.join("fixtures/case");
		copy_dir(&source, &destination);
		let goal = if normalize {
			"Implement normalize_title"
		} else {
			"Implement add_one"
		};
		let filter = if normalize {
			"tests::trims_and_collapses_whitespace"
		} else {
			"tests::adds_one"
		};
		let suite = suite_root.join("suite.toml");
		fs::write(&suite, format!("schema_version=1\nname=\"fake-suite\"\nrepetitions=1\ntimeout_secs=60\nmax_total_cost_usd=1.0\n[[cases]]\nid=\"case\"\ntemplate=\"fixtures/case\"\ngoal=\"{goal}\"\nallowed_paths=[\"src/lib.rs\"]\ncargo_test_filter=\"{filter}\"\n")).unwrap();
		let candidate = root.join("candidate.toml");
		fs::write(&candidate, "schema_version=1\nname=\"fake\"\nmodel=\"cheap\"\nmax_turns=10\nmax_tokens=1000\nmax_cost_usd=0.1\n").unwrap();
		(suite, candidate, root.join("runs"))
	}

	fn copy_dir(source: &Path, destination: &Path) {
		fs::create_dir_all(destination).unwrap();
		for entry in fs::read_dir(source).unwrap() {
			let entry = entry.unwrap();
			let target = destination.join(entry.file_name());
			if entry.file_type().unwrap().is_dir() {
				copy_dir(&entry.path(), &target);
			} else {
				fs::copy(entry.path(), target).unwrap();
			}
		}
	}

	#[test]
	fn fake_agent_produces_real_verified_patch_and_durable_artifacts() {
		let root = temp_root();
		let (suite, candidate, runs) = write_suite(&root, false);
		let output = run_lab_with_executor(
			&suite,
			&candidate,
			&runs,
			"verified",
			&FakeAgent { off_scope: false },
		)
		.unwrap();
		assert!(output.report.complete);
		assert!(output.report.host_unchanged);
		assert_eq!(output.report.summary.verified_trials, 1);
		assert_eq!(output.report.summary.cost_reported_trials, 1);
		assert_eq!(output.report.summary.cost_per_verified_patch, Some(0.01));
		let trial = &output.report.trials[0];
		assert!(!trial.acceptance.initial_passed);
		assert!(trial.acceptance.final_passed);
		assert!(trial.fixture.scope_checked && trial.fixture.scope_passed);
		assert!(output.run_dir.join(&trial.fixture.patch_file).is_file());
		assert!(output.report_path.is_file());
		let _ = fs::remove_dir_all(root);
	}

	#[test]
	fn off_scope_fake_agent_cannot_be_verified() {
		let root = temp_root();
		let (suite, candidate, runs) = write_suite(&root, true);
		let output = run_lab_with_executor(
			&suite,
			&candidate,
			&runs,
			"scope",
			&FakeAgent { off_scope: true },
		)
		.unwrap();
		assert_eq!(output.report.summary.verified_trials, 0);
		assert_eq!(output.report.summary.scope_violations, 1);
		assert!(!output.report.trials[0].verified);
		let _ = fs::remove_dir_all(root);
	}

	struct NeverCalledAgent;

	impl LabAgentExecutor for NeverCalledAgent {
		fn execute(
			&self,
			_request: &AgentRequest,
			_cwd: &Path,
			_timeout: Duration,
		) -> Result<AgentExecution, String> {
			panic!("an already-green fixture must not dispatch an agent")
		}
	}

	#[test]
	fn already_green_fixture_is_invalid_before_agent_dispatch() {
		let root = temp_root();
		let (suite, candidate, runs) = write_suite(&root, false);
		let template = root.join("suite/fixtures/case/src/lib.rs");
		let source = fs::read_to_string(&template).unwrap();
		fs::write(&template, source.replace("value\n}", "value + 1\n}")).unwrap();
		let error =
			run_lab_with_executor(&suite, &candidate, &runs, "green", &NeverCalledAgent)
				.expect_err("an already-green fixture must be rejected");
		assert!(error.contains("initial pass"), "{error}");
		assert!(!runs.join("green/run.json").exists());
		let _ = fs::remove_dir_all(root);
	}
	#[test]
	fn relative_agent_program_must_resolve_or_error() {
		let missing = PathBuf::from(format!("missing-relative-agent-{}", std::process::id()));
		let error = resolve_agent_program(&missing)
			.expect_err("a relative program must not fall back to its raw path");
		assert!(error.contains("relative --agent-program"), "{error}");
		assert!(error.contains(&missing.display().to_string()), "{error}");

		let resolved = resolve_agent_program(Path::new("Cargo.toml"))
			.expect("an existing relative program must canonicalize");
		assert!(resolved.is_absolute());
		assert_eq!(
			resolved,
			Path::new("Cargo.toml").canonicalize_plain().unwrap()
		);

		let absolute_missing = std::env::temp_dir()
			.join(format!("missing-absolute-agent-{}", std::process::id()));
		assert_eq!(
			resolve_agent_program(&absolute_missing).expect("absolute paths pass through"),
			absolute_missing
		);
	}
}
