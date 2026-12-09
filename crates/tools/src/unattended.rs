//! What an unattended run may execute through `shell`, decided before anyone is asked.
//!
//! A shell command is arbitrary, so [`crate::shell`] asks a person every time, and refuses
//! outright where there is nobody to ask. An unattended run — `refinery swarm --run` — has
//! nobody, so it installs a policy here first: grants, each naming a role (or every role) and
//! the command patterns that role may run. A command no grant names is refused, and the refusal
//! says so in the words the model reads.
//!
//! The policy never widens what an interactive session may do. It is consulted only where there
//! is no interactive session to ask, and with no policy installed that path refuses as it did.

use std::sync::{Arc, LazyLock, RwLock};

/// One role's permission to run a set of commands without asking anyone. The configuration
/// reads it from a file, so it is the base crate's shape rather than a second one here.
pub use refinery_base::ShellGrant;

/// What the installed policy says about one command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellDecision {
	/// A grant for this role names the command, so it runs without asking anyone.
	Allowed,
	/// No grant names it. The reason is what the model is told.
	Denied(String),
}

/// The grants an unattended run was given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnattendedPolicy {
	grants: Vec<ShellGrant>,
}

impl UnattendedPolicy {
	/// A policy over `grants`. An empty policy allows nothing.
	pub fn new(grants: Vec<ShellGrant>) -> Self {
		Self { grants }
	}

	/// Whether any grant was given at all.
	pub fn is_empty(&self) -> bool {
		self.grants.is_empty()
	}

	/// What the policy says about `command` for `role`, which is `None` outside a worker.
	pub fn decide(&self, role: Option<&str>, command: &str) -> ShellDecision {
		let command = command.trim();
		if let Some(reason) = refused_shape(command) {
			return ShellDecision::Denied(reason);
		}
		let granted = self.grants.iter().any(|grant| {
			role_matches(grant.role.as_deref(), role)
				&& grant
					.commands
					.iter()
					.any(|pattern| glob_match(pattern.trim(), command))
		});
		if granted {
			return ShellDecision::Allowed;
		}
		ShellDecision::Denied(format!(
			"no unattended shell grant allows `{}` for role `{}`",
			first_line(command),
			role.unwrap_or("none")
		))
	}
}

/// The characters that turn one command into several. A grant names a command, so a command
/// that smuggles a second one past the pattern would make the pattern meaningless.
const CONTROL: &[char] = &[';', '&', '|', '`', '>', '<', '\n', '\r'];

/// Why a command is refused whatever the grants say, or `None` when its shape is plain.
fn refused_shape(command: &str) -> Option<String> {
	if command.is_empty() {
		return Some("the command is empty".to_string());
	}
	if command.contains("$(") {
		return Some(
			"an unattended command must be one simple command; `$(` runs another inside it"
				.to_string(),
		);
	}
	command
		.chars()
		.find(|found| CONTROL.contains(found))
		.map(|found| {
			format!("an unattended command must be one simple command; it contains `{found}`")
		})
}

/// Whether a grant for `grant` reaches `role`. A grant with no role reaches every role; a grant
/// that names one reaches only that one, and never a caller with no role to name.
fn role_matches(grant: Option<&str>, role: Option<&str>) -> bool {
	match (grant, role) {
		(None, _) => true,
		(Some(grant), Some(role)) => grant.trim().eq_ignore_ascii_case(role.trim()),
		(Some(_), None) => false,
	}
}

/// The command as it is named in a refusal: its first line, and never a long one.
fn first_line(command: &str) -> String {
	command
		.lines()
		.next()
		.unwrap_or_default()
		.chars()
		.take(120)
		.collect()
}

/// Whether `pattern` matches the whole of `text`, with `*` for any run of characters and `?`
/// for exactly one. Anchored at both ends, so `cargo test*` never matches `cargo testx && rm`.
fn glob_match(pattern: &str, text: &str) -> bool {
	let pattern: Vec<char> = pattern.chars().collect();
	let text: Vec<char> = text.chars().collect();
	let (mut at, mut seen) = (0usize, 0usize);
	let (mut star, mut resume) = (usize::MAX, 0usize);
	while seen < text.len() {
		if at < pattern.len() && (pattern[at] == '?' || pattern[at] == text[seen]) {
			at += 1;
			seen += 1;
		} else if at < pattern.len() && pattern[at] == '*' {
			star = at;
			resume = seen;
			at += 1;
		} else if star != usize::MAX {
			at = star + 1;
			resume += 1;
			seen = resume;
		} else {
			return false;
		}
	}
	while at < pattern.len() && pattern[at] == '*' {
		at += 1;
	}
	at == pattern.len()
}

static POLICY: LazyLock<RwLock<Option<Arc<UnattendedPolicy>>>> =
	LazyLock::new(|| RwLock::new(None));

/// Install the policy an unattended run answers to, replacing any policy already there.
pub fn install_unattended_policy(policy: UnattendedPolicy) {
	let mut slot = POLICY.write().unwrap_or_else(|error| error.into_inner());
	*slot = Some(Arc::new(policy));
}

/// Take the policy away, so `shell` refuses an unattended command as it did before.
pub fn clear_unattended_policy() {
	let mut slot = POLICY.write().unwrap_or_else(|error| error.into_inner());
	*slot = None;
}

/// The installed policy, if an unattended run installed one.
pub fn unattended_policy() -> Option<Arc<UnattendedPolicy>> {
	POLICY
		.read()
		.unwrap_or_else(|error| error.into_inner())
		.clone()
}

#[cfg(test)]
mod tests;
