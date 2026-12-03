//! Canonicalization, containment, and overlap matching of task read/write scopes.

use crate::loop_v1::paths::CanonicalizeExt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::repo::resolve_repo_layout;

/// Normalized read/write path boundaries for a delegated task.
///
/// Empty `owns` or `reads` preserves legacy unrestricted behavior for that access mode.
/// Non-empty entries are canonical crate-relative paths matched by exact equality or
/// directory descendant (`entry == "."` or `path == entry` or `path.starts_with("{entry}/")`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskScope {
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub owns: Vec<String>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub reads: Vec<String>,
	/// Additive read-only marker: reads stay unrestricted unless narrowed by `reads`, but every
	/// write is denied regardless of `owns`. Serialized only when `true`, so legacy disk
	/// formats deserialize unchanged as unrestricted-on-reads scopes.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub read_only: bool,
}

/// Exact-or-descendant matcher on already-normalized crate-relative paths.
#[inline]
pub fn scope_entry_matches(scope_entry: &str, candidate_rel: &str) -> bool {
	if scope_entry == "." {
		return true;
	}
	if candidate_rel == "." {
		return false;
	}
	candidate_rel == scope_entry
		|| candidate_rel
			.strip_prefix(scope_entry)
			.is_some_and(|rest| rest.starts_with('/'))
}

/// Normalize a single user-supplied scope entry relative to `host_workspace`.
///
/// Returns `Ok(None)` for blank input, `Ok(Some(normalized))` for valid paths, and `Err` if the
/// path escapes `host_workspace` via `..` or an outside absolute path.
pub fn normalize_scope_entry_for_workspace(
	host_workspace: &Path,
	raw: &str,
) -> Result<Option<String>, String> {
	let trimmed = raw.trim();
	if trimmed.is_empty() {
		return Ok(None);
	}

	let mut text = trimmed.replace('\\', "/");
	while let Some(prefix) = text.strip_suffix("/**") {
		text = if prefix.is_empty() {
			".".to_string()
		} else {
			prefix.to_string()
		};
	}
	if text == "**" {
		text = ".".to_string();
	}

	let layout_opt = resolve_repo_layout(host_workspace).ok();

	if Path::new(&text).is_absolute() {
		let canonical_ws = host_workspace
			.canonicalize_plain()
			.unwrap_or_else(|_| host_workspace.to_path_buf());
		let mut clean_abs = std::path::PathBuf::new();
		for comp in Path::new(&text).components() {
			match comp {
				std::path::Component::Prefix(p) => clean_abs.push(p.as_os_str()),
				std::path::Component::RootDir => clean_abs.push(comp.as_os_str()),
				std::path::Component::CurDir => {}
				std::path::Component::ParentDir => {
					if !clean_abs.pop() {
						return Err(format!("scope path '{trimmed}' escapes root directory"));
					}
				}
				std::path::Component::Normal(seg) => clean_abs.push(seg),
			}
		}
		if let Ok(rel) = clean_abs.strip_prefix(&canonical_ws) {
			let rel_str = rel.to_string_lossy().replace('\\', "/");
			let trimmed_rel = rel_str.trim_matches('/');
			return Ok(Some(if trimmed_rel.is_empty() {
				".".to_string()
			} else {
				trimmed_rel.to_string()
			}));
		}
		if let Some(layout) = &layout_opt
			&& let Ok(repo_rel) = clean_abs.strip_prefix(&layout.git_root)
			&& let Ok(crate_rel) = repo_rel.strip_prefix(&layout.crate_rel_path)
		{
			let rel_str = crate_rel.to_string_lossy().replace('\\', "/");
			let trimmed_rel = rel_str.trim_matches('/');
			return Ok(Some(if trimmed_rel.is_empty() {
				".".to_string()
			} else {
				trimmed_rel.to_string()
			}));
		}
		return Err(format!(
			"scope path '{trimmed}' resolves outside workspace '{}'",
			host_workspace.display()
		));
	}

	let mut stack: Vec<&str> = Vec::new();
	for part in text.split('/') {
		match part {
			"" | "." => {}
			".." => {
				if stack.pop().is_none() {
					return Err(format!("scope path '{trimmed}' escapes workspace root"));
				}
			}
			seg => stack.push(seg),
		}
	}

	let mut joined = if stack.is_empty() {
		".".to_string()
	} else {
		stack.join("/")
	};

	if joined != "."
		&& let Some(layout) = &layout_opt
	{
		let crate_rel = layout.crate_rel_path.to_string_lossy().replace('\\', "/");
		let prefix = crate_rel.trim_matches('/');
		if !prefix.is_empty() {
			if joined == prefix {
				joined = ".".to_string();
			} else if let Some(rest) = joined
				.strip_prefix(prefix)
				.and_then(|rest| rest.strip_prefix('/'))
			{
				joined = rest.to_string();
			}
		}
	}

	Ok(Some(joined))
}

fn normalize_scope_list<I, S>(host_workspace: &Path, items: I) -> Result<Vec<String>, String>
where
	I: IntoIterator<Item = S>,
	S: AsRef<str>,
{
	let mut out = Vec::new();
	for item in items {
		if let Some(norm) = normalize_scope_entry_for_workspace(host_workspace, item.as_ref())?
			&& !out.contains(&norm)
		{
			out.push(norm);
		}
	}
	Ok(out)
}

#[allow(dead_code)]
impl TaskScope {
	pub fn unrestricted() -> Self {
		Self::default()
	}

	/// A scope whose reads stay unrestricted (unless narrowed by `reads`) but whose every
	/// write is denied, independent of `owns`.
	pub fn read_only() -> Self {
		Self {
			owns: Vec::new(),
			reads: Vec::new(),
			read_only: true,
		}
	}

	pub fn try_new<IO, IR, SO, SR>(owns: IO, reads: IR) -> Result<Self, String>
	where
		IO: IntoIterator<Item = SO>,
		IR: IntoIterator<Item = SR>,
		SO: AsRef<str>,
		SR: AsRef<str>,
	{
		let host = crate::loop_v1::tools::workspace::workspace_root();
		Self::try_for_workspace(&host, owns, reads)
	}

	pub fn try_for_workspace<IO, IR, SO, SR>(
		host_workspace: &Path,
		owns: IO,
		reads: IR,
	) -> Result<Self, String>
	where
		IO: IntoIterator<Item = SO>,
		IR: IntoIterator<Item = SR>,
		SO: AsRef<str>,
		SR: AsRef<str>,
	{
		Ok(Self {
			owns: normalize_scope_list(host_workspace, owns)?,
			reads: normalize_scope_list(host_workspace, reads)?,
			read_only: false,
		})
	}

	pub fn from_optional(
		owns: Option<&[String]>,
		reads: Option<&[String]>,
	) -> Result<Self, String> {
		let host = crate::loop_v1::tools::workspace::workspace_root();
		Self::from_optional_for_workspace(&host, owns, reads)
	}

	pub fn from_optional_for_workspace(
		host_workspace: &Path,
		owns: Option<&[String]>,
		reads: Option<&[String]>,
	) -> Result<Self, String> {
		Self::try_for_workspace(
			host_workspace,
			owns.unwrap_or(&[]).iter().map(String::as_str),
			reads.unwrap_or(&[]).iter().map(String::as_str),
		)
	}

	#[inline]
	pub fn is_unrestricted(&self) -> bool {
		self.owns.is_empty() && self.reads.is_empty() && !self.read_only
	}

	#[inline]
	pub fn has_explicit_owns(&self) -> bool {
		!self.owns.is_empty()
	}

	#[inline]
	pub fn has_explicit_reads(&self) -> bool {
		!self.reads.is_empty()
	}

	/// Effective readable entries when read access is restricted (`reads ∪ owns`), or empty if unrestricted.
	pub fn effective_reads(&self) -> Vec<String> {
		if self.reads.is_empty() {
			return Vec::new();
		}
		let mut combined = self.reads.clone();
		for owned in &self.owns {
			if !combined.contains(owned) {
				combined.push(owned.clone());
			}
		}
		combined
	}

	/// Check read access against an already-normalized crate-relative path (`"."` or `"a/b.rs"`).
	#[inline]
	pub fn allows_read_rel(&self, rel_path: &str) -> bool {
		if rel_path.starts_with("../") || rel_path == ".." {
			return false;
		}
		if self.reads.is_empty() {
			return true;
		}
		self.reads
			.iter()
			.chain(self.owns.iter())
			.any(|entry| scope_entry_matches(entry, rel_path))
	}

	/// Check write access against an already-normalized crate-relative path (`"."` or `"a/b.rs"`).
	#[inline]
	pub fn allows_write_rel(&self, rel_path: &str) -> bool {
		if rel_path.starts_with("../") || rel_path == ".." {
			return false;
		}
		if self.read_only {
			return false;
		}
		if !self.allows_read_rel(rel_path) {
			return false;
		}
		if self.owns.is_empty() {
			return true;
		}
		self.owns
			.iter()
			.any(|entry| scope_entry_matches(entry, rel_path))
	}

	/// Returns `true` when `rel_path` is either writable itself or an ancestor directory of an owned path.
	pub fn overlaps_write_rel(&self, rel_path: &str) -> bool {
		if self.owns.is_empty() {
			return self.allows_read_rel(rel_path)
				|| self
					.reads
					.iter()
					.any(|entry| scope_entry_matches(rel_path, entry));
		}
		self.owns.iter().any(|owned| {
			scope_entry_matches(owned, rel_path) || scope_entry_matches(rel_path, owned)
		})
	}

	/// Check read access for an arbitrary user/repo path relative to `host_workspace`.
	pub fn allows_read(&self, host_workspace: &Path, raw_path: &str) -> bool {
		match normalize_scope_entry_for_workspace(host_workspace, raw_path) {
			Ok(Some(rel)) => self.allows_read_rel(&rel),
			Ok(None) => self.allows_read_rel("."),
			Err(_) => false,
		}
	}

	/// Check write access for an arbitrary user/repo path relative to `host_workspace`.
	pub fn allows_write(&self, host_workspace: &Path, raw_path: &str) -> bool {
		match normalize_scope_entry_for_workspace(host_workspace, raw_path) {
			Ok(Some(rel)) => self.allows_write_rel(&rel),
			Ok(None) => self.allows_write_rel("."),
			Err(_) => false,
		}
	}

	/// Detect whether two explicit `owns` scopes overlap (exact match, ancestor, or descendant).
	///
	/// Empty `owns` on either side returns `None` to preserve legacy unrestricted worker behavior.
	pub fn overlaps_owns(&self, other: &Self) -> Option<(String, String)> {
		if self.owns.is_empty() || other.owns.is_empty() {
			return None;
		}
		for mine in &self.owns {
			for theirs in &other.owns {
				if scope_entry_matches(mine, theirs) || scope_entry_matches(theirs, mine) {
					return Some((mine.clone(), theirs.clone()));
				}
			}
		}
		None
	}

	/// Returns `true` when `self` (parent scope) contains `child` on both read and write axes.
	pub fn contains(&self, child: &Self) -> bool {
		self.ensure_contains(child).is_ok()
	}

	/// Validate that `child` does not widen `self` on either read or write access.
	pub fn ensure_contains(&self, child: &Self) -> Result<(), String> {
		self.ensure_contains_with_mode(child, true)
	}

	/// Validate child containment, allowing non-mutating leaf scouts with omitted `owns` to keep
	/// `child.owns` empty without treating them as requesting unrestricted write access.
	pub fn ensure_contains_with_mode(
		&self,
		child: &Self,
		require_owns_when_parent_restricted: bool,
	) -> Result<(), String> {
		if self.read_only && !child.read_only {
			return Err(
				"nested child scope cannot remove a parent's read-only restriction"
					.to_string(),
			);
		}
		if !self.owns.is_empty() {
			if child.owns.is_empty() {
				if require_owns_when_parent_restricted {
					return Err(format!(
						"nested child scope cannot have unrestricted `owns` when parent owns [{}]",
						self.owns.join(", ")
					));
				}
			} else {
				for owned in &child.owns {
					if !self.allows_write_rel(owned) {
						return Err(format!(
							"nested child owns path '{owned}' is outside parent owns scope [{}]",
							self.owns.join(", ")
						));
					}
				}
			}
		} else if !self.reads.is_empty() {
			for owned in &child.owns {
				if !self.allows_read_rel(owned) {
					return Err(format!(
						"nested child owns path '{owned}' is outside parent read scope [{}]",
						self.effective_reads().join(", ")
					));
				}
			}
		}

		if !self.reads.is_empty() {
			if child.reads.is_empty() {
				return Err(format!(
					"nested child scope cannot have unrestricted `reads` when parent reads are restricted to [{}]",
					self.effective_reads().join(", ")
				));
			}
			for read_path in &child.reads {
				if !self.allows_read_rel(read_path) {
					return Err(format!(
						"nested child reads path '{read_path}' is outside parent read scope [{}]",
						self.effective_reads().join(", ")
					));
				}
			}
		}

		Ok(())
	}

	/// Resolve a nested child's effective [`TaskScope`] from optional spec fields under `self` (parent).
	///
	/// Omitted (`None`) fields inherit the parent's active restrictions; explicit (`Some`) fields are
	/// normalized and validated so a child can narrow—never widen—its parent's scope.
	pub fn resolve_child_scope(
		&self,
		host_workspace: &Path,
		child_owns: Option<&[String]>,
		child_reads: Option<&[String]>,
		inherit_owns_when_omitted: bool,
	) -> Result<Self, String> {
		let explicit_owns = child_owns.is_some();
		let owns = match child_owns {
			Some(list) => {
				normalize_scope_list(host_workspace, list.iter().map(String::as_str))?
			}
			None if inherit_owns_when_omitted && !self.owns.is_empty() => self.owns.clone(),
			None => Vec::new(),
		};
		let reads = match child_reads {
			Some(list) => {
				normalize_scope_list(host_workspace, list.iter().map(String::as_str))?
			}
			None if !self.reads.is_empty() => self.effective_reads(),
			None => Vec::new(),
		};

		let child = Self {
			owns,
			reads,
			read_only: self.read_only,
		};
		self.ensure_contains_with_mode(&child, explicit_owns || inherit_owns_when_omitted)?;
		Ok(child)
	}

	/// Return changed crate-relative paths that fall outside explicit `owns` (empty when `owns` is unrestricted).
	pub fn off_scope_files_rel(&self, changed_rel_files: &[String]) -> Vec<String> {
		if self.read_only {
			return changed_rel_files.to_vec();
		}
		if self.owns.is_empty() {
			return Vec::new();
		}
		changed_rel_files
			.iter()
			.filter(|path| !self.allows_write_rel(path))
			.cloned()
			.collect()
	}
}

/// Convert a Git-repository-relative path (from `git diff`/`git status`) into a crate-relative path.
///
/// Paths outside the crate subdirectory inside a monorepo retain `../` prefixes so they never
/// falsely match crate-relative `owns` scopes.
pub fn normalize_repo_changed_path(host_workspace: &Path, repo_rel_path: &str) -> String {
	let cleaned = repo_rel_path
		.trim()
		.replace('\\', "/")
		.trim_start_matches("./")
		.trim_matches('/')
		.to_string();
	let Ok(layout) = resolve_repo_layout(host_workspace) else {
		return cleaned;
	};
	let crate_rel = layout.crate_rel_path.to_string_lossy().replace('\\', "/");
	let prefix = crate_rel.trim_matches('/');
	if prefix.is_empty() {
		return cleaned;
	}
	if cleaned == prefix {
		return ".".to_string();
	}
	if let Some(rest) = cleaned
		.strip_prefix(prefix)
		.and_then(|rest| rest.strip_prefix('/'))
	{
		return rest.to_string();
	}
	let depth = prefix.split('/').filter(|seg| !seg.is_empty()).count();
	let up = vec![".."; depth].join("/");
	if cleaned.is_empty() {
		up
	} else {
		format!("{up}/{cleaned}")
	}
}

/// Convert a host-crate-relative or repository-relative scope to one canonical form.
pub fn normalize_repo_scope_path(host_workspace: &Path, path: &str) -> String {
	let mut normalized = path.trim().replace('\\', "/");
	while let Some(rest) = normalized.strip_prefix("./") {
		normalized = rest.to_string();
	}
	let Ok(layout) = resolve_repo_layout(host_workspace) else {
		return normalized;
	};
	let prefix = layout.crate_rel_path.to_string_lossy().replace('\\', "/");
	if !prefix.is_empty()
		&& normalized != prefix
		&& !normalized.starts_with(&format!("{prefix}/"))
	{
		normalized = format!("{prefix}/{normalized}");
	}
	normalized
}

/// Return whether a repository-relative changed path falls within declared scopes.
pub fn path_in_scope(host_workspace: &Path, changed: &str, scopes: &[String]) -> bool {
	if scopes.is_empty() {
		return true;
	}
	let changed = normalize_repo_scope_path(host_workspace, changed);
	scopes
		.iter()
		.map(|scope| normalize_repo_scope_path(host_workspace, scope))
		.any(|scope| changed == scope || changed.starts_with(&format!("{scope}/")))
}

/// Canonicalize a user-facing task path relative to the configured crate root.
pub fn normalize_task_scope_path(path: &str) -> String {
	let host = crate::loop_v1::tools::workspace::workspace_root();
	let repo_path = normalize_repo_scope_path(&host, path);
	let Ok(layout) = resolve_repo_layout(&host) else {
		return repo_path;
	};
	let crate_rel = layout.crate_rel_path.to_string_lossy().replace('\\', "/");
	let prefix = crate_rel.trim_matches('/');
	if prefix.is_empty() {
		repo_path
	} else {
		repo_path
			.strip_prefix(&format!("{prefix}/"))
			.unwrap_or(&repo_path)
			.to_string()
	}
}
#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn read_only_scope_is_restricted_and_cannot_be_widened() {
		let parent = TaskScope::read_only();
		assert!(!parent.is_unrestricted());
		assert!(parent.ensure_contains(&TaskScope::default()).is_err());
		let files = vec!["src/lib.rs".to_string(), "README.md".to_string()];
		assert_eq!(parent.off_scope_files_rel(&files), files);
	}
}
