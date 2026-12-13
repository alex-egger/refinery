//! Candidate/outcome data types and the verifier callback signature shared by Refinery modules.

use refinery_base::Error;
use serde::{Deserialize, Serialize};
use std::{
	future::Future,
	path::{Path, PathBuf},
	pin::Pin,
};

/// A completed worker Git branch queued for Refinery integration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefineryCandidate {
	pub label: String,
	pub branch: String,
	pub worktree_git_root: Option<PathBuf>,
	pub acceptance_filter: Option<String>,
}

/// Structured result of a Refinery integration batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefineryOutcome {
	pub merged_branches: Vec<String>,
	pub merged_commit: Option<String>,
	/// `(branch, failure_diagnostics)` for any rejected/conflicting branches.
	pub failed_branches: Vec<(String, String)>,
	pub fast_forwarded_host: bool,
	pub summary: String,
}

pub(crate) type VerifyFn = dyn for<'a> Fn(
		&'a Path,
		Option<&'a str>,
	) -> Pin<Box<dyn Future<Output = Result<(), Error>> + Send + 'a>>
	+ Send
	+ Sync;
