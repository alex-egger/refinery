//! Synchronous CLI facades for Loop Lab: `lab run`, `lab compare`, and the internal
//! no-argument `lab-agent` worker protocol.

use std::{
	fs,
	io::Read,
	path::{Path, PathBuf},
};

use serde_json::{Value, json};

use super::{
	agent::{AgentRequest, install_request_switches, run_lab_agent},
	compare::{CompareOptions, compare_reports},
	ledger,
	model::{LabRunReport, parse_lab_run_report_json, validate_report},
	runner::{LabRunOutput, run_lab, run_lab_at},
};

const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_AGENT_REQUEST_BYTES: u64 = 1024 * 1024;
const RUN_USAGE: &str = "usage: lab run SUITE.toml --candidate CANDIDATE.toml [--output-dir DIR] [--agent-program PATH]";
const COMPARE_USAGE: &str = "usage: lab compare (BASELINE.json | --baseline NAME) CANDIDATE.json [--ledger PATH] [--max-cost-increase-percent N] [--alpha P] [--allow-unattributable]";
const LEDGER_USAGE: &str = "usage: lab ledger list [--ledger PATH] | lab ledger record REPORT.json --name NAME [--ledger PATH] [--replace]";

pub fn run_lab_cli(args: &[String]) -> i32 {
	match dispatch(args) {
		Ok((code, value)) => {
			print_json(&value);
			code
		}
		Err(error) => cli_error(error),
	}
}

fn dispatch(args: &[String]) -> Result<(i32, Value), (i32, String)> {
	if args.is_empty() || matches!(args[0].as_str(), "help" | "--help" | "-h") {
		return Ok((0, help_json()));
	}
	match args[0].as_str() {
		"run" => run_command(&args[1..]),
		"compare" => compare_command(&args[1..]),
		"ledger" => ledger_command(&args[1..]),
		unknown => Err((
			2,
			format!("unknown lab subcommand `{unknown}`; use `lab help`"),
		)),
	}
}

fn run_command(args: &[String]) -> Result<(i32, Value), (i32, String)> {
	let suite_path = args
		.first()
		.filter(|arg| !arg.starts_with('-'))
		.ok_or_else(|| (2, RUN_USAGE.to_string()))?;
	let mut candidate = None;
	let mut output_dir = None;
	let mut agent_program = None;
	let mut index = 1;
	while index < args.len() {
		let (slot, name) = match args[index].as_str() {
			"--candidate" => (&mut candidate, "--candidate"),
			"--output-dir" => (&mut output_dir, "--output-dir"),
			"--agent-program" => (&mut agent_program, "--agent-program"),
			unknown => return Err((2, format!("unknown lab run argument `{unknown}`"))),
		};
		index += 1;
		let value = args
			.get(index)
			.filter(|value| !value.starts_with('-'))
			.ok_or_else(|| (2, format!("{name} requires a path")))?;
		if slot.replace(PathBuf::from(value)).is_some() {
			return Err((2, format!("duplicate {name}")));
		}
		index += 1;
	}
	let candidate = candidate
		.ok_or_else(|| (2, "lab run requires --candidate CANDIDATE.toml".to_string()))?;
	let program = match agent_program {
		Some(program) => program,
		None => std::env::current_exe()
			.map_err(|error| (1, format!("current executable: {error}")))?,
	};
	let suite = Path::new(suite_path);
	let output = match output_dir {
		Some(dir) => run_lab_at(suite, &candidate, &program, &dir),
		None => run_lab(suite, &candidate, Some(&program)),
	}
	.map_err(|error| (1, error.to_string()))?;
	validate_report(&output.report).map_err(|error| (1, error.to_string()))?;
	let success = output.report.complete
		&& output.report.host_unchanged
		&& output.report.summary.failed_trials == 0;
	let value = run_output_json(&output)?;
	Ok((if success { 0 } else { 1 }, value))
}

fn compare_command(args: &[String]) -> Result<(i32, Value), (i32, String)> {
	let mut positional: Vec<&str> = Vec::new();
	let mut baseline_name: Option<String> = None;
	let mut ledger_path: Option<PathBuf> = None;
	let mut options = CompareOptions::default();
	let mut limit_given = false;
	let mut alpha_given = false;
	let mut index = 0;
	while index < args.len() {
		match args[index].as_str() {
			"--allow-unattributable" => {
				options.allow_unattributable = true;
				index += 1;
				continue;
			}
			"--baseline" => {
				index += 1;
				let raw = args
					.get(index)
					.ok_or_else(|| (2, "--baseline requires a name".to_string()))?;
				if baseline_name.replace(raw.clone()).is_some() {
					return Err((2, "duplicate --baseline".to_string()));
				}
			}
			"--ledger" => {
				index += 1;
				let raw = args
					.get(index)
					.ok_or_else(|| (2, "--ledger requires a path".to_string()))?;
				if ledger_path.replace(PathBuf::from(raw)).is_some() {
					return Err((2, "duplicate --ledger".to_string()));
				}
			}
			"--max-cost-increase-percent" => {
				index += 1;
				let raw = args
					.get(index)
					.ok_or_else(|| (2, "cost limit requires a number".to_string()))?;
				let parsed: f64 = raw
					.parse()
					.map_err(|_| (2, format!("invalid cost limit `{raw}`")))?;
				if !parsed.is_finite() || parsed < 0.0 || parsed > 1_000_000.0 {
					return Err((
						2,
						"cost limit must be finite and between 0 and 1000000".to_string(),
					));
				}
				if limit_given {
					return Err((2, "duplicate cost limit".to_string()));
				}
				limit_given = true;
				options.max_cost_increase_percent = Some(parsed);
			}
			"--alpha" => {
				index += 1;
				let raw = args
					.get(index)
					.ok_or_else(|| (2, "alpha requires a number".to_string()))?;
				let parsed: f64 = raw
					.parse()
					.map_err(|_| (2, format!("invalid alpha `{raw}`")))?;
				if !parsed.is_finite() || parsed <= 0.0 || parsed > 1.0 {
					return Err((2, "alpha must be finite and within (0, 1]".to_string()));
				}
				if alpha_given {
					return Err((2, "duplicate alpha".to_string()));
				}
				alpha_given = true;
				options.alpha = parsed;
			}
			unknown if unknown.starts_with('-') => {
				return Err((2, format!("unknown comparison argument `{unknown}`")));
			}
			path => positional.push(path),
		}
		index += 1;
	}
	let (baseline, candidate) = match (baseline_name.as_deref(), positional.len()) {
		(Some(name), 1) => (
			load_named_baseline(name, ledger_path.as_deref())?,
			load_report(Path::new(positional[0]))?,
		),
		(None, 2) => (
			load_report(Path::new(positional[0]))?,
			load_report(Path::new(positional[1]))?,
		),
		(Some(_), 0) => {
			return Err((
				2,
				"--baseline needs a candidate report as its argument".to_string(),
			));
		}
		(Some(_), _) => {
			return Err((
				2,
				"--baseline replaces the first report argument; give exactly one candidate report"
					.to_string(),
			));
		}
		(None, _) => return Err((2, COMPARE_USAGE.to_string())),
	};
	let comparison = compare_reports(&baseline, &candidate, options)
		.map_err(|error| (2, error.to_string()))?;
	let passed = comparison.passed;
	let value = serde_json::to_value(comparison).map_err(|error| (1, error.to_string()))?;
	Ok((if passed { 0 } else { 1 }, value))
}

/// The internal worker reads exactly one bounded JSON request from stdin and writes one JSON
/// telemetry value to stdout. No arguments, no environment-dependent provider configuration in
/// the request, and no free-form text on either stream.
pub fn run_lab_agent_cli() -> i32 {
	refinery_catalog::arm_mounting();
	let mut raw = String::new();
	match std::io::Read::take(&mut std::io::stdin(), MAX_AGENT_REQUEST_BYTES + 1)
		.read_to_string(&mut raw)
	{
		Ok(_) => {}
		Err(error) => return cli_error((2, format!("cannot read agent request: {error}"))),
	}
	if raw.len() as u64 > MAX_AGENT_REQUEST_BYTES {
		return cli_error((2, "agent request exceeds 1 MiB".to_string()));
	}
	let request: AgentRequest = match serde_json::from_str(&raw) {
		Ok(request) => request,
		Err(error) => return cli_error((2, format!("invalid agent request: {error}"))),
	};
	// The switches go in before anything else runs, so no offer list this process builds —
	// the root's, a hosted worker's, the model on this machine's — is ever unswitched.
	if let Err(error) = install_request_switches(&request) {
		return cli_error((2, format!("invalid agent request: {error}")));
	}
	match run_lab_agent(request) {
		Ok(telemetry) => match serde_json::to_string_pretty(&telemetry) {
			Ok(json) => {
				refinery_base::out::print(&format!("{json}\n"));
				0
			}
			Err(error) => cli_error((1, error.to_string())),
		},
		Err(error) => cli_error((1, error.to_string())),
	}
}

/// The baseline a name in the ledger points at, read through the report it names.
fn load_named_baseline(
	name: &str,
	ledger_path: Option<&Path>,
) -> Result<LabRunReport, (i32, String)> {
	let path = ledger_path
		.map(Path::to_path_buf)
		.unwrap_or_else(ledger::default_ledger_path);
	let entry = ledger::resolve(&path, name).map_err(|error| (2, error.to_string()))?;
	load_report(Path::new(&entry.report_path))
}

/// `lab ledger list` and `lab ledger record`.
fn ledger_command(args: &[String]) -> Result<(i32, Value), (i32, String)> {
	let mut positional: Vec<&str> = Vec::new();
	let mut name: Option<String> = None;
	let mut ledger_path: Option<PathBuf> = None;
	let mut replace = false;
	let mut index = 0;
	while index < args.len() {
		match args[index].as_str() {
			"--replace" => {
				replace = true;
				index += 1;
				continue;
			}
			"--name" => {
				index += 1;
				let raw = args
					.get(index)
					.ok_or_else(|| (2, "--name requires a value".to_string()))?;
				if name.replace(raw.clone()).is_some() {
					return Err((2, "duplicate --name".to_string()));
				}
			}
			"--ledger" => {
				index += 1;
				let raw = args
					.get(index)
					.ok_or_else(|| (2, "--ledger requires a path".to_string()))?;
				if ledger_path.replace(PathBuf::from(raw)).is_some() {
					return Err((2, "duplicate --ledger".to_string()));
				}
			}
			unknown if unknown.starts_with('-') => {
				return Err((2, format!("unknown ledger argument `{unknown}`")));
			}
			value => positional.push(value),
		}
		index += 1;
	}
	let path = ledger_path.unwrap_or_else(ledger::default_ledger_path);
	let shown = path.to_string_lossy().into_owned();
	match positional.as_slice() {
		["list"] => {
			let entries = ledger::entries(&path).map_err(|error| (2, error.to_string()))?;
			Ok((
				0,
				json!({"schema_version": 1, "ledger": shown, "entries": entries}),
			))
		}
		["record", report] => {
			let name =
				name.ok_or_else(|| (2, "ledger record requires --name NAME".to_string()))?;
			let report_path = Path::new(report);
			let loaded = load_report(report_path)?;
			// Absolute, so a name resolves the same way from any working directory.
			let absolute = std::path::absolute(report_path).map_err(|error| {
				(
					2,
					format!("cannot resolve {}: {error}", report_path.display()),
				)
			})?;
			let entry = ledger::entry_from_report(&loaded, &name, &absolute.to_string_lossy())
				.map_err(|error| (2, error.to_string()))?;
			ledger::record(&path, entry.clone(), replace)
				.map_err(|error| (2, error.to_string()))?;
			Ok((
				0,
				json!({"schema_version": 1, "ledger": shown, "entry": entry}),
			))
		}
		_ => Err((2, LEDGER_USAGE.to_string())),
	}
}

fn load_report(path: &Path) -> Result<LabRunReport, (i32, String)> {
	let bytes = fs::read(path)
		.map_err(|error| (2, format!("cannot read {}: {error}", path.display())))?;
	if bytes.len() as u64 > MAX_FILE_BYTES {
		return Err((2, format!("{} exceeds 2 MiB", path.display())));
	}
	let raw = String::from_utf8(bytes)
		.map_err(|error| (2, format!("report is not UTF-8: {error}")))?;
	let report = parse_lab_run_report_json(&raw).map_err(|error| (2, error.to_string()))?;
	validate_report(&report).map_err(|error| (2, error.to_string()))?;
	Ok(report)
}

/// Emit the report together with durable artifact pointers. The report is also nested so callers
/// can consume either shape without re-reading `run.json` from disk.
fn run_output_json(output: &LabRunOutput) -> Result<Value, (i32, String)> {
	let report = serde_json::to_value(&output.report)
		.map_err(|error| (1, format!("cannot encode run report: {error}")))?;
	let mut value = report.clone();
	let object = value
		.as_object_mut()
		.ok_or_else(|| (1, "run report is not a JSON object".to_string()))?;
	object.insert("report".to_string(), report);
	object.insert(
		"run_dir".to_string(),
		json!(output.run_dir.to_string_lossy().into_owned()),
	);
	object.insert(
		"report_path".to_string(),
		json!(output.report_path.to_string_lossy().into_owned()),
	);
	Ok(value)
}

fn print_json(value: &Value) {
	refinery_base::out::print(&format!(
		"{}\n",
		serde_json::to_string_pretty(value).unwrap_or_else(|_| {
			json!({"schema_version":1,"error":"serialization failed"}).to_string()
		})
	));
}

fn cli_error((code, error): (i32, String)) -> i32 {
	eprintln!("{}", json!({"schema_version":1,"error":error}));
	code
}

fn help_json() -> Value {
	json!({
		"schema_version": 1,
		"commands": [
			RUN_USAGE,
			COMPARE_USAGE,
			LEDGER_USAGE,
			"lab-agent"
		],
		"ledger": "an append-only JSON Lines file outside the build tree; a baseline is recorded under a name and resolved by it",
		"execution": "real isolated fixture Git repositories and a fresh polecat subprocess per trial",
		"artifacts": "output-dir/run.json plus per-trial patch and bounded logs",
		"verified": "initial acceptance fails on the shown and the held-out test, agent exits successfully and completes, both acceptances pass afterwards, changed files are in scope, and patch evidence is complete",
		"safety": "no host dispatch or landing; bounded fixture copies; provider cost caps; process-group timeout; host status diff",
		"comparison": "requires identical suite, fixture, executor, and candidate coverage, and two different candidate configurations",
		"attribution": "fails closed when the two runs were built differently, unless --allow-unattributable is given",
		"significance": "exact McNemar test over matched case/repetition pairs; only a significant fall fails, and an inconclusive delta is never reported as an improvement",
		"cost_gate": "fails closed when a cost limit is requested but provider-reported cost is unavailable"
	})
}
