//! The `refactor_rename` arguments, checked and defaulted: what to match, how, and what to do
//! afterwards.

use rig::tool::ToolExecutionError;

use super::RefactorRenameArgs;
use crate::outline::is_ident_byte;
use crate::workspace::GlobMatcher;

/// What one call asked for, once its arguments have been read.
pub(super) struct Options {
	pub(super) glob: Option<GlobMatcher>,
	/// Require identifier boundaries around each match.
	pub(super) word_boundary: bool,
	/// Skip comments and string literals, which only applies to Rust files.
	pub(super) code_only: bool,
	pub(super) dry_run: bool,
	/// Run `cargo fmt` and `cargo check` once the files are written.
	pub(super) verify_check: bool,
}

/// Read the arguments. A rename that finds nothing, changes nothing, or asks for a verify mode
/// that does not exist is rejected before any file is touched.
pub(super) fn read(args: &RefactorRenameArgs) -> Result<Options, ToolExecutionError> {
	if args.find.is_empty() {
		return Err(ToolExecutionError::other("`find` must not be empty"));
	}
	if args.find == args.replace {
		return Err(ToolExecutionError::other(
			"`find` and `replace` are identical (no-op)",
		));
	}

	let verify_check = match args.verify.as_deref().map(str::trim) {
		None | Some("" | "none") => false,
		Some("check") => true,
		Some(other) => {
			return Err(ToolExecutionError::other(format!(
				"invalid `verify` mode '{other}' (expected 'none' or 'check')"
			)));
		}
	};

	let glob = match args
		.glob
		.as_deref()
		.map(str::trim)
		.filter(|s| !s.is_empty())
	{
		Some(g) => Some(GlobMatcher::new(g)?),
		None => None,
	};

	// A `find` that starts and ends on identifier bytes is an identifier, so boundaries are the
	// right default for it.
	let f_bytes = args.find.as_bytes();
	let default_wb = is_ident_byte(f_bytes[0]) && is_ident_byte(f_bytes[f_bytes.len() - 1]);

	Ok(Options {
		glob,
		word_boundary: args.word_boundary.unwrap_or(default_wb),
		code_only: args.code_only.unwrap_or(true),
		dry_run: args.dry_run.unwrap_or(false),
		verify_check,
	})
}
