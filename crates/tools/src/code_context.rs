//! Deterministic, budgeted code-context aggregation (`code_context`).
//!
//! Resolves `symbols` and/or sandboxed `paths` into one compact, deterministic text digest —
//! definitions (body-free signatures or bounded bodies), imports, module map, references,
//! heuristic call sites, and nearby related tests — grouped by file with per-file content
//! revision IDs and a query fingerprint.
//!
//! Guarantees:
//! - **Read-only & sandboxed**: every path resolves through
//!   [`super::workspace::resolve_workspace_path`] (root containment, task read scope, secret
//!   blocking); workspace-wide symbol search additionally checks the task read scope up front.
//! - **Budgeted**: `token_budget` (default 4000, clamped to 256..=16000) bounds the response by
//!   UTF-8 bytes (`4x`), characters (`4x`), and an approximate token estimate simultaneously, so
//!   output can never overflow even with pathological multi-byte or very long lines (each line
//!   is clipped UTF-8-safely at 150 chars at plan-build time).
//! - **Resumable**: overflowing plans are sliced deterministically; the trailing `continue:`
//!   line carries an opaque cursor (`ccx1.<query_fp>.<plan_fp>.<offset>`) binding the normalized
//!   query fingerprint and the content-plan fingerprint. Re-sending the identical args with
//!   `continuation` resumes at the exact next line — no duplicated or skipped content — and
//!   stale/mismatched cursors fail with actionable errors instead of silently drifting.
//!
//! Submodules:
//! - query: query normalization, include/detail parsing, and continuation cursors.
//! - scope: sandboxed scope loading (path resolution and the workspace `.rs` walk).
//! - plan: outline parsing and deterministic, budgeted plan construction.
//! - render: UTF-8-safe line clipping and token-budgeted slice rendering.

use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use plan::build_plan;
use query::{normalize_query, parse_cursor};
use render::render_slice;
use scope::load_scope;

mod plan;
mod query;
mod render;
mod scope;

#[cfg(test)]
#[rustfmt::skip]
mod tests;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CodeContextArgs {
	/// Symbol names or `Type::method` paths to resolve (at least one of `symbols`/`paths`).
	#[serde(default)]
	pub symbols: Option<Vec<String>>,
	/// Workspace files or directories scoping the context (sandbox-resolved).
	#[serde(default)]
	pub paths: Option<Vec<String>>,
	/// Sections to include: definitions only by default; imports/module_map are explicit opt-in.
	#[serde(default)]
	pub include: Option<Vec<String>>,
	/// Approximate output token budget (default 4000, clamped to 256..=16000).
	#[serde(default)]
	pub token_budget: Option<usize>,
	/// Definition rendering detail: `signatures` (body-free, default) or `full` (bounded bodies).
	#[serde(default)]
	pub detail: Option<String>,
	/// Opaque cursor from a prior result's `continue:` line (re-send with identical query args).
	#[serde(default)]
	pub continuation: Option<String>,
}

/// Deterministic, budgeted code-context aggregation tool.
pub struct CodeContext;

impl rig::tool::Tool for CodeContext {
	const NAME: &'static str = "code_context";
	type Error = ToolExecutionError;
	type Args = CodeContextArgs;
	type Output = String;

	fn description(&self) -> String {
		"Deterministic, budgeted code context for symbols/paths. Defaults to body-free definitions only (narrow); pass `include: ['imports','module_map']` for broad paths-only exploration, or references/calls/tests for usage context. Grouped by file with per-file revision IDs and opaque continuation cursors. Read-only; never invokes Cargo or an LLM."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({
			"type": "object",
			"properties": {
				"symbols": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Symbol names or 'Type::method' paths to resolve (at least one of `symbols`/`paths` required; max 12)"
				},
				"paths": {
					"type": "array",
					"items": { "type": "string" },
					"description": "Workspace files or directories to scope the context to (sandbox-resolved; max 12)"
				},
				"include": {
					"type": "array",
					"items": {
						"type": "string",
						"enum": ["definition", "definitions", "references", "calls", "tests", "imports", "module_map"]
					},
					"description": "Sections to include (default: definitions only; imports and module_map are explicit opt-in — add them for broad paths-only exploration)"
				},
				"token_budget": {
					"type": "integer",
					"minimum": 256,
					"maximum": 16000,
					"description": "Approximate output token budget (default 4000, clamped to 256..=16000)"
				},
				"detail": {
					"type": "string",
					"enum": ["signatures", "full"],
					"description": "Definition rendering: body-free signatures (default) or bounded bodies"
				},
				"continuation": {
					"type": "string",
					"description": "Opaque cursor from a prior result's 'continue:' line; re-send with the identical query args to resume exactly where the previous slice stopped"
				}
			}
		})
	}

	async fn call(
		&self,
		_ctx: &mut rig::tool::ToolContext,
		args: Self::Args,
	) -> Result<Self::Output, Self::Error> {
		self.call_chain(args).await
	}
}

refinery_base::tool_chain!(CodeContext, |self, args| code_context_exec(args));

pub(super) fn code_context_exec(args: CodeContextArgs) -> Result<String, ToolExecutionError> {
	let query = normalize_query(&args)?;
	let scope = load_scope(&query)?;
	let plan = build_plan(&query, &scope);

	let (start, continued) = match args
		.continuation
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		None => (0, false),
		Some(raw) => {
			let (cursor_qfp, cursor_plan_fp, offset) = parse_cursor(raw)?;
			if cursor_qfp != query.fingerprint {
				return Err(ToolExecutionError::other(format!(
					"continuation cursor '{raw}' was issued for query fingerprint \
{cursor_qfp:08x} but this call normalized to {:08x}: re-send the exact original \
`symbols`/`paths`/`include`/`detail`/`token_budget` args, or drop `continuation` to start a \
fresh query",
					query.fingerprint
				)));
			}
			if cursor_plan_fp != plan.plan_fp {
				return Err(ToolExecutionError::other(format!(
					"continuation cursor '{raw}' is stale: workspace content changed since it \
was issued (plan fingerprint {cursor_plan_fp:08x} vs current {:08x}); re-run the query \
without `continuation` for a fresh deterministic plan",
					plan.plan_fp
				)));
			}
			if offset > plan.lines.len() {
				return Err(ToolExecutionError::other(format!(
					"continuation offset {offset} is beyond the end of the plan ({} lines); \
the query is already complete — re-run without `continuation`",
					plan.lines.len()
				)));
			}
			if offset == plan.lines.len() {
				return Ok(format!(
					"code_context qfp={:08x}: continuation offset {offset} is at the end of \
the plan (query complete; re-run without `continuation` for a fresh copy)",
					query.fingerprint
				));
			}
			(offset, true)
		}
	};

	Ok(render_slice(&plan, &query, start, continued))
}
