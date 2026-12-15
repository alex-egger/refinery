//! What a lab run leaves out or keeps only: the one subtraction every offer list goes through.
//!
//! A Loop Lab candidate may name tools to `leave_out` or a `keep_only` list. The run's child
//! installs them once with [`set`] before any agent starts, and every list of offered tools —
//! the root's, a hosted worker's, the model on this machine's — is passed through [`apply`] as
//! its final step, so a switched-out tool is absent from every offer list of that run and from
//! nowhere else. The subtraction is idempotent, so a list built through both funnels is not
//! subtracted twice, and a process that installs nothing sees lists exactly as before.

use std::collections::BTreeSet;
use std::sync::{LazyLock, Mutex, MutexGuard};

use refinery_base::Error;

use super::ROOT_NATIVE_TOOL_NAMES;

/// The switches one run runs under. `leave_out` and `keep_only` are two ways to say the same
/// thing, so a candidate carries one of them, never both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolSwitches {
	leave_out: BTreeSet<String>,
	keep_only: Option<BTreeSet<String>>,
}

impl ToolSwitches {
	/// The switches for those names. Any tool that is not a native tool is an error here, so a
	/// typo fails the candidate's load instead of silently offering nothing.
	pub fn new(
		leave_out: Option<&[String]>,
		keep_only: Option<&[String]>,
	) -> Result<Self, Error> {
		if leave_out.is_some() && keep_only.is_some() {
			return Err("leave_out and keep_only are two ways to say the same thing; a candidate carries one of them".into());
		}
		if keep_only.is_some_and(|names| names.is_empty()) {
			return Err("keep_only would offer nothing; name the tools the run keeps".into());
		}
		validate_names("leave_out", leave_out.unwrap_or(&[]))?;
		validate_names("keep_only", keep_only.unwrap_or(&[]))?;
		Ok(Self {
			leave_out: leave_out.unwrap_or(&[]).iter().cloned().collect(),
			keep_only: keep_only.map(|names| names.iter().cloned().collect()),
		})
	}

	/// Whether these switches leave `name` on an offer list.
	pub fn offers(&self, name: &str) -> bool {
		if self.leave_out.contains(name) {
			return false;
		}
		match &self.keep_only {
			Some(keep_only) => keep_only.contains(name),
			None => true,
		}
	}
}

/// Every name must be a native tool. MCP exposure is already selector-based, so a switch is
/// about the offer lists this crate compiles, and those hold native names.
pub fn validate_names(field: &str, names: &[String]) -> Result<(), Error> {
	let unknown: Vec<&str> = names
		.iter()
		.map(String::as_str)
		.filter(|name| !ROOT_NATIVE_TOOL_NAMES.contains(name))
		.collect();
	if unknown.is_empty() {
		return Ok(());
	}
	Err(format!(
		"{field} names tools that are not native tools: {}; a switch can only subtract what an offer list can hold",
		unknown.join(", ")
	)
	.into())
}

/// The switches of the run this process serves. Installed once, read on every list build.
static SWITCHES: LazyLock<Mutex<Option<ToolSwitches>>> = LazyLock::new(|| Mutex::new(None));

/// Install the switches a run runs under, or `None` to run unswitched. A lab run's child calls
/// this once from its request, before any agent starts.
pub fn set(switches: Option<ToolSwitches>) {
	*guard() = switches;
}

/// The one subtraction. Pass a finished offer list through; what comes back is what the run's
/// switches leave of it, in the same order. With nothing installed, the list is returned as it
/// came, so a process that never names switches behaves exactly as before.
pub fn apply(names: Vec<String>) -> Vec<String> {
	let guard = guard();
	let Some(switches) = guard.as_ref() else {
		return names;
	};
	names
		.into_iter()
		.filter(|name| switches.offers(name))
		.collect()
}

fn guard() -> MutexGuard<'static, Option<ToolSwitches>> {
	SWITCHES.lock().unwrap_or_else(|error| error.into_inner())
}

/// The tests run in one binary and the switches are process state, so a list built by one test
/// is narrowed by the switches another test has installed at that moment. Every test that
/// installs switches and every test that builds a list through [`apply`], whatever module it is
/// in, takes this one lock: two locks, one per module, narrowed the lists just the same.
#[cfg(test)]
pub(crate) static SERIES: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod tests;
