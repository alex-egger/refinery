//! Pure Loop Lab schema: validated benchmark suites, candidate configurations, trial evidence,
//! and honest run summaries.
//!
//! This module performs no agent execution and no workspace mutation. It only parses, validates,
//! and fingerprints data, so a later runner can bind every reported number to a reproducible
//! suite/candidate/fixture identity. All externally parsed types use `deny_unknown_fields` and
//! explicit bounds; fingerprints are FNV-1a over canonical semantic JSON (not security hashes).

mod parse;
mod report;
mod suite;
mod trial;
mod validate;

pub(crate) use parse::{candidate_fingerprint, parse_lab_run_report_json, suite_fingerprint};
// The ledger names a baseline with the same rules a case id follows, so one validator serves
// both rather than two drifting apart.
#[cfg(test)]
pub(crate) use parse::{parse_candidate_config_toml, parse_lab_suite_toml};
pub(crate) use report::{
	LabRunReport, RunSummary, honest_cost_per_verified, summarize, validate_report,
};
pub(crate) use suite::{CandidateConfig, CandidateTopology, LabCase, LabSuite};
pub(crate) use trial::{AcceptanceRecord, AgentTelemetry, FixtureEvidence, TrialRecord};
pub(crate) use validate::{bounded_text, validate_safe_token};

/// Only Loop Lab schema version understood by this crate.
///
/// Version 3 lets a candidate name a convoy topology, so a run reports how a topology solves
/// a fixture rather than only how one worker does. Version 2 required held-out acceptance
/// evidence on every trial. A version 1 report was judged only by the test the agent was told
/// about, so it can measure a patch that teaches to the test and nothing else; it is refused
/// rather than compared.
pub(crate) const LAB_SCHEMA_VERSION: u32 = 3;
/// Hard ceiling on a raw TOML/JSON input document (1 MiB, matching ProofPatch inputs).
pub(crate) const MAX_RAW_INPUT_BYTES: usize = 1024 * 1024;

const MAX_CASES: usize = 32;
const MAX_REPETITIONS: u32 = 20;
const MAX_TIMEOUT_SECS: u64 = 3600;
const MAX_TURNS: usize = 200;
const MAX_TOKENS: u64 = 10_000_000;
const MAX_TRIALS: usize = MAX_CASES * MAX_REPETITIONS as usize;
const MAX_NAME_CHARS: usize = 80;
const MAX_ID_CHARS: usize = 64;
const MAX_TOKEN_CHARS: usize = 128;
const MAX_GOAL_CHARS: usize = 4_000;
const MAX_TEMPLATE_CHARS: usize = 240;
const MAX_FILTER_CHARS: usize = 200;
const MAX_SUFFIX_CHARS: usize = 2_000;
pub(crate) const MAX_TEXT_CHARS: usize = 400;
pub(crate) const MAX_ARTIFACT_PATH_CHARS: usize = 512;
const MAX_COMMAND_CHARS: usize = 4_096;
pub(crate) const MAX_LOG_CHARS: usize = 64_000;
const MAX_LIST_ITEMS: usize = 1_024;
const MAX_RETRIES: u32 = 1_000;
const MAX_DURATION_MS: u64 = 24 * 60 * 60 * 1_000;
const DEFAULT_HARNESS_VERSION: &str = "unknown";
const DEFAULT_EXECUTOR: &str = "agent_subprocess_v1";
