//! The `serde`-backed verbosity modes: how much detail the transcript keeps.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Controls how much reasoning and tool payload detail is committed to scrollback.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verbosity {
	#[default]
	#[serde(alias = "v")]
	Verbose,
	#[serde(alias = "f", alias = "all")]
	Full,
	#[serde(alias = "c", alias = "quiet")]
	Compact,
}

impl Verbosity {
	pub fn cycle(self) -> Self {
		match self {
			Self::Verbose => Self::Full,
			Self::Full => Self::Compact,
			Self::Compact => Self::Verbose,
		}
	}

	pub fn from_arg(arg: &str) -> Option<Self> {
		let normalized = arg.trim().to_ascii_lowercase();
		serde_json::from_value(Value::String(normalized)).ok()
	}

	pub fn label(self) -> &'static str {
		match self {
			Self::Verbose => "verbose",
			Self::Full => "full",
			Self::Compact => "compact",
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn verbosity_cycles_and_parses_serde_aliases() {
		assert_eq!(Verbosity::Verbose.cycle(), Verbosity::Full);
		assert_eq!(Verbosity::Full.cycle(), Verbosity::Compact);
		assert_eq!(Verbosity::Compact.cycle(), Verbosity::Verbose);

		assert_eq!(Verbosity::from_arg("Full"), Some(Verbosity::Full));
		assert_eq!(Verbosity::from_arg("quiet"), Some(Verbosity::Compact));
		assert_eq!(Verbosity::from_arg("v"), Some(Verbosity::Verbose));
		assert_eq!(Verbosity::from_arg("invalid"), None);
		assert_eq!(
			serde_json::to_string(&Verbosity::Compact).unwrap(),
			"\"compact\""
		);
	}
}
