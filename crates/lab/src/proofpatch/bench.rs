//! Deterministic, credential-free ProofPatch contract benchmarks.
//!
//! `contract_v1` measures compiler/evidence behavior only. It deliberately does not claim that an
//! agent produced a working patch. Future agent executors must use a different executor identifier.

use std::{
	collections::BTreeSet,
	path::{Path, PathBuf},
	time::Instant,
};

use serde::{Deserialize, Serialize};

use refinery_base::Error;
use refinery_base::error::Context as _;
use refinery_base::paths::CanonicalizeExt;
use refinery_swarm::convoy::Convoy;

use refinery_swarm::change_spec::io::{current_root, read_bounded_regular};
use refinery_swarm::change_spec::{compile_change_spec, parse_change_spec};

use super::evidence::evidence_report;

pub(crate) const BENCH_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BenchOperation {
	Compile,
	Evidence,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct BenchCase {
	id: String,
	operation: BenchOperation,
	spec: String,
	#[serde(default)]
	convoy: Option<String>,
	#[serde(default = "default_expect_success")]
	expect_success: bool,
	#[serde(default)]
	error_contains: Option<String>,
	#[serde(default)]
	expected_status: Option<String>,
	#[serde(default)]
	expected_verified: Option<bool>,
	#[serde(default)]
	expected_manual_landing: Option<bool>,
}

const fn default_expect_success() -> bool {
	true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct BenchSuite {
	schema_version: u32,
	name: String,
	cases: Vec<BenchCase>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct BenchOutcome {
	pub case_id: String,
	pub executor: &'static str,
	pub passed: bool,
	pub status: Option<String>,
	pub verified: Option<bool>,
	pub manual_landing: Option<bool>,
	pub diagnostic: String,
	pub elapsed_micros: u64,
	pub cost_usd: u8,
	pub tokens: u64,
	pub retries: u32,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct BenchReport {
	pub schema_version: u32,
	pub suite: String,
	pub executor: &'static str,
	pub passed: bool,
	pub total: usize,
	pub passed_cases: usize,
	pub failed_cases: usize,
	pub outcomes: Vec<BenchOutcome>,
	pub limitation: &'static str,
}

#[derive(Debug)]
struct ObservedCase {
	status: Option<String>,
	verified: Option<bool>,
	manual_landing: Option<bool>,
}

fn validate_suite(suite: &mut BenchSuite) -> Result<(), Error> {
	if suite.schema_version != BENCH_SCHEMA_VERSION {
		return Err(format!(
			"unsupported benchmark schema_version {}",
			suite.schema_version
		)
		.into());
	}
	suite.name = suite.name.trim().to_string();
	if suite.name.is_empty() || suite.name.chars().count() > 120 {
		return Err("benchmark name must contain 1..=120 characters".into());
	}
	if suite.cases.is_empty() || suite.cases.len() > 128 {
		return Err("benchmark must contain between 1 and 128 cases".into());
	}
	let mut ids = BTreeSet::new();
	for case in &suite.cases {
		if case.id.trim().is_empty() || case.id.chars().count() > 120 {
			return Err("every benchmark case id must contain 1..=120 characters".into());
		}
		if !ids.insert(case.id.clone()) {
			return Err(format!("duplicate benchmark case id `{}`", case.id).into());
		}
		if case.spec.trim().is_empty() {
			return Err(format!("case `{}` has an empty spec path", case.id).into());
		}
		match case.operation {
			BenchOperation::Compile => {
				if case.convoy.is_some()
					|| case.expected_status.is_some()
					|| case.expected_verified.is_some()
				{
					return Err(format!(
						"compile case `{}` has evidence-only expectations",
						case.id
					)
					.into());
				}
			}
			BenchOperation::Evidence => {
				if case
					.convoy
					.as_deref()
					.is_none_or(|path| path.trim().is_empty())
				{
					return Err(format!("evidence case `{}` requires convoy", case.id).into());
				}
				if case.expected_manual_landing.is_some() {
					return Err(format!(
						"evidence case `{}` has a compile-only expectation",
						case.id
					)
					.into());
				}
			}
		}
		if case.expect_success && case.error_contains.is_some() {
			return Err(format!(
				"successful case `{}` cannot declare error_contains",
				case.id
			)
			.into());
		}
		if !case.expect_success
			&& case
				.error_contains
				.as_deref()
				.is_none_or(|needle| needle.trim().is_empty())
		{
			return Err(format!(
				"expected-failure case `{}` requires non-empty error_contains",
				case.id
			)
			.into());
		}
	}
	// Stable execution and report order independent of TOML authoring order.
	suite.cases.sort_by(|a, b| a.id.cmp(&b.id));
	Ok(())
}

fn evaluate_case(
	case: &BenchCase,
	load: &dyn Fn(&str) -> Result<String, Error>,
) -> Result<ObservedCase, Error> {
	let spec = parse_change_spec(&load(&case.spec)?)?;
	match case.operation {
		BenchOperation::Compile => {
			let payload = compile_change_spec(&spec, false)?;
			if payload["dispatch"] != false || payload["action"] != "create" {
				return Err("compiler emitted an unexpected action/dispatch policy".into());
			}
			Ok(ObservedCase {
				status: None,
				verified: None,
				manual_landing: payload["tasks"][0]["contract"]["manual_landing"].as_bool(),
			})
		}
		BenchOperation::Evidence => {
			let convoy_path = case.convoy.as_deref().ok_or("missing convoy path")?;
			let convoy: Convoy =
				serde_json::from_str(&load(convoy_path)?).context("invalid Convoy JSON")?;
			let report = evidence_report(&convoy, Some(&spec))?;
			Ok(ObservedCase {
				status: Some(report.status),
				verified: Some(report.verified),
				manual_landing: None,
			})
		}
	}
}

fn execute_case(
	case: &BenchCase,
	load: &dyn Fn(&str) -> Result<String, Error>,
) -> BenchOutcome {
	let started = Instant::now();
	let result = evaluate_case(case, load);
	let mut diagnostics = Vec::new();
	let mut observed = None;
	let passed = match (&result, case.expect_success) {
		(Ok(value), true) => {
			observed = Some(value);
			let mut passed = true;
			if let Some(expected) = &case.expected_status
				&& value.status.as_deref() != Some(expected)
			{
				passed = false;
				diagnostics.push(format!(
					"expected status `{expected}`, got {:?}",
					value.status
				));
			}
			if let Some(expected) = case.expected_verified
				&& value.verified != Some(expected)
			{
				passed = false;
				diagnostics.push(format!(
					"expected verified={expected}, got {:?}",
					value.verified
				));
			}
			if let Some(expected) = case.expected_manual_landing
				&& value.manual_landing != Some(expected)
			{
				passed = false;
				diagnostics.push(format!(
					"expected manual_landing={expected}, got {:?}",
					value.manual_landing
				));
			}
			passed
		}
		(Ok(_), false) => {
			diagnostics.push("expected the case to fail, but it succeeded".into());
			false
		}
		(Err(_), true) => false,
		(Err(error), false) => {
			if let Some(expected) = &case.error_contains
				&& !error.to_string().contains(expected)
			{
				diagnostics.push(format!("error did not contain `{expected}`"));
			}
			diagnostics.is_empty()
		}
	};
	if let Err(error) = &result {
		diagnostics.push(error.to_string().chars().take(500).collect());
	}
	if diagnostics.is_empty() {
		diagnostics.push("ok".into());
	}
	let (status, verified, manual_landing) = observed.map_or((None, None, None), |value| {
		(value.status.clone(), value.verified, value.manual_landing)
	});
	BenchOutcome {
		case_id: case.id.clone(),
		executor: "contract_v1",
		passed,
		status,
		verified,
		manual_landing,
		diagnostic: diagnostics.join("; "),
		elapsed_micros: started.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,
		cost_usd: 0,
		tokens: 0,
		retries: 0,
	}
}

pub(crate) fn run_contract_bench_from_raw(
	suite_root: &Path,
	raw: &str,
) -> Result<BenchReport, Error> {
	let mut suite: BenchSuite = toml::from_str(raw).context("invalid benchmark TOML")?;
	validate_suite(&mut suite)?;
	let loader = |path: &str| read_bounded_regular(suite_root, path);
	let outcomes = suite
		.cases
		.iter()
		.map(|case| execute_case(case, &loader))
		.collect::<Vec<_>>();
	let passed_cases = outcomes.iter().filter(|outcome| outcome.passed).count();
	let failed_cases = outcomes.len() - passed_cases;
	Ok(BenchReport {
		schema_version: BENCH_SCHEMA_VERSION,
		suite: suite.name,
		executor: "contract_v1",
		passed: failed_cases == 0,
		total: outcomes.len(),
		passed_cases,
		failed_cases,
		outcomes,
		limitation: "contract_v1 benchmarks spec/evidence semantics only; no agent patch was executed",
	})
}

pub(crate) fn run_contract_bench(path: &str) -> Result<BenchReport, Error> {
	let root = current_root()?;
	let raw = read_bounded_regular(&root, path)?;
	let suite_path = PathBuf::from(path);
	let suite_path = if suite_path.is_absolute() {
		suite_path
	} else {
		root.join(suite_path)
	};
	let suite_path = suite_path
		.canonicalize_plain()
		.context("cannot canonicalize benchmark path")?;
	let suite_root = suite_path
		.parent()
		.ok_or("benchmark path has no parent directory")?;
	run_contract_bench_from_raw(suite_root, &raw)
}
