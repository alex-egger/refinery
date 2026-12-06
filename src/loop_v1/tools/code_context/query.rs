//! Query normalization for `code_context`: arg validation, include/detail parsing, and
//! fingerprinted continuation cursor encoding.

use rig::tool::ToolExecutionError;

use crate::loop_v1::tools::workspace::fnv1a64;

use super::CodeContextArgs;

/// Opaque continuation cursor prefix (format: `ccx1.<query_fp>.<plan_fp>.<offset>`).
const CURSOR_PREFIX: &str = "ccx1";
const DEFAULT_TOKEN_BUDGET: usize = 4000;
const MIN_TOKEN_BUDGET: usize = 256;
const MAX_TOKEN_BUDGET: usize = 16000;

const MAX_SYMBOLS: usize = 12;
const MAX_PATHS: usize = 12;

/// Normalized, fingerprinted view of a `code_context` query.
#[derive(Debug, Clone)]
pub(super) struct NormalizedQuery {
	pub(super) symbols: Vec<String>,
	pub(super) paths: Vec<String>,
	pub(super) include: IncludeSet,
	pub(super) detail: Detail,
	pub(super) token_budget: usize,
	pub(super) fingerprint: u64,
}

/// Requested output sections (default: definitions only; imports + module_map are opt-in).
#[derive(Debug, Clone, Copy)]
pub(super) struct IncludeSet {
	pub(super) definitions: bool,
	pub(super) references: bool,
	pub(super) calls: bool,
	pub(super) tests: bool,
	pub(super) imports: bool,
	pub(super) module_map: bool,
}

impl IncludeSet {
	pub(super) fn none() -> Self {
		Self {
			definitions: false,
			references: false,
			calls: false,
			tests: false,
			imports: false,
			module_map: false,
		}
	}

	fn default_set() -> Self {
		Self {
			definitions: true,
			..Self::none()
		}
	}

	/// Canonical section names in fixed render order.
	pub(super) fn names(self) -> Vec<&'static str> {
		[
			(self.definitions, "definitions"),
			(self.references, "references"),
			(self.calls, "calls"),
			(self.tests, "tests"),
			(self.imports, "imports"),
			(self.module_map, "module_map"),
		]
		.iter()
		.filter(|(on, _)| *on)
		.map(|(_, name)| *name)
		.collect()
	}
}

/// Definition rendering detail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Detail {
	Signatures,
	Full,
}

impl Detail {
	pub(super) fn name(self) -> &'static str {
		match self {
			Self::Signatures => "signatures",
			Self::Full => "full",
		}
	}
}

// ── Query normalization ──────────────────────────────────────────────────────

pub(super) fn normalize_query(
	args: &CodeContextArgs,
) -> Result<NormalizedQuery, ToolExecutionError> {
	let symbols = normalize_list(args.symbols.as_deref(), MAX_SYMBOLS, "symbols")?;
	let paths = normalize_list(args.paths.as_deref(), MAX_PATHS, "paths")?;
	let include = parse_include(args.include.as_ref())?;
	let detail = parse_detail(args.detail.as_deref())?;
	let token_budget = args
		.token_budget
		.unwrap_or(DEFAULT_TOKEN_BUDGET)
		.clamp(MIN_TOKEN_BUDGET, MAX_TOKEN_BUDGET);

	if symbols.is_empty() && paths.is_empty() {
		return Err(ToolExecutionError::other(
			"provide at least one entry in `symbols` or `paths`; continuation cursors must be \
re-sent with the identical original query args",
		));
	}

	let canonical = format!(
		"v1|s={}|p={}|i={}|d={}|b={token_budget}",
		symbols.join(","),
		paths.join(","),
		include.names().join(","),
		detail.name(),
	);
	Ok(NormalizedQuery {
		symbols,
		paths,
		include,
		detail,
		token_budget,
		fingerprint: fnv1a64(canonical.as_bytes()),
	})
}

/// Trim, sort, and dedupe a raw arg list, rejecting oversized inputs with an actionable error.
fn normalize_list(
	raw: Option<&[String]>,
	cap: usize,
	field: &str,
) -> Result<Vec<String>, ToolExecutionError> {
	let mut out: Vec<String> = raw
		.unwrap_or(&[])
		.iter()
		.map(|s| s.trim().to_string())
		.filter(|s| !s.is_empty())
		.collect();
	if out.len() > cap {
		return Err(ToolExecutionError::other(format!(
			"too many `{field}` entries ({}, max {cap})",
			out.len()
		)));
	}
	out.sort();
	out.dedup();
	Ok(out)
}

pub(super) fn parse_include(
	raw: Option<&Vec<String>>,
) -> Result<IncludeSet, ToolExecutionError> {
	let Some(list) = raw else {
		return Ok(IncludeSet::default_set());
	};
	if list.is_empty() {
		return Ok(IncludeSet::default_set());
	}
	let mut set = IncludeSet::none();
	for item in list {
		match item.trim().to_ascii_lowercase().as_str() {
			"definition" | "definitions" | "defs" => set.definitions = true,
			"references" | "refs" => set.references = true,
			"calls" | "call" => set.calls = true,
			"tests" | "test" => set.tests = true,
			"imports" | "import" => set.imports = true,
			"module_map" | "modulemap" | "module-map" | "modules" => set.module_map = true,
			other => {
				return Err(ToolExecutionError::other(format!(
					"unknown include section '{other}'; supported: definition(s), references, \
calls, tests, imports, module_map"
				)));
			}
		}
	}
	Ok(set)
}

pub(super) fn parse_detail(raw: Option<&str>) -> Result<Detail, ToolExecutionError> {
	match raw
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.unwrap_or("signatures")
	{
		"signatures" => Ok(Detail::Signatures),
		"full" => Ok(Detail::Full),
		other => Err(ToolExecutionError::other(format!(
			"unknown detail '{other}'; supported: 'signatures', 'full'"
		))),
	}
}

// ── Cursor encoding ──────────────────────────────────────────────────────────

pub(super) fn encode_cursor(query_fp: u64, plan_fp: u64, offset: usize) -> String {
	format!("{CURSOR_PREFIX}.{query_fp:08x}.{plan_fp:08x}.{offset}")
}

pub(super) fn parse_cursor(raw: &str) -> Result<(u64, u64, usize), ToolExecutionError> {
	let parts: Vec<&str> = raw.split('.').collect();
	if parts.len() != 4 || parts[0] != CURSOR_PREFIX {
		return Err(ToolExecutionError::other(format!(
			"invalid continuation cursor '{raw}': expected \
'{CURSOR_PREFIX}.<query_fp>.<plan_fp>.<offset>' exactly as returned by the prior result's \
'continue:' line"
		)));
	}
	let qfp = u64::from_str_radix(parts[1], 16).map_err(|_| {
		ToolExecutionError::other(format!(
			"invalid query fingerprint '{}' in continuation cursor '{raw}'",
			parts[1]
		))
	})?;
	let plan_fp = u64::from_str_radix(parts[2], 16).map_err(|_| {
		ToolExecutionError::other(format!(
			"invalid plan fingerprint '{}' in continuation cursor '{raw}'",
			parts[2]
		))
	})?;
	let offset = parts[3].parse::<usize>().map_err(|_| {
		ToolExecutionError::other(format!(
			"invalid offset '{}' in continuation cursor '{raw}'",
			parts[3]
		))
	})?;
	Ok((qfp, plan_fp, offset))
}
