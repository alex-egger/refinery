//! Role parsing for delegated subagent launches and Convoy task creation.

use super::specialists::{canonical_role_names, for_each_specialist};
use super::types::SwarmRole;
use crate::Error;

/// Accepted user-facing role names paired with their canonical launch role.
///
/// Shared by the strict delegate parser and the strict Convoy creation parser.
pub const ROLE_ALIASES: &[(&str, SwarmRole)] = SwarmRole::ALIASES;

/// Canonical role names exposed by the `swarm_orchestrate` schema.
pub const CANONICAL_ROLE_NAMES: &[&str] = for_each_specialist!(canonical_role_names,
{
	"research",
	"polecat",
	"convoy_lead",
	"rig_lead",
});

fn canonical_role(raw: &str) -> Option<SwarmRole> {
	let normalized = raw.trim().to_ascii_lowercase();
	ROLE_ALIASES
		.iter()
		.find(|(alias, _)| *alias == normalized.as_str())
		.map(|(_, role)| *role)
}

/// What a role can be called, as both refusals say.
fn expected_roles() -> String {
	format!(
		"research, polecat/engineer, convoy_lead, rig_lead, or a specialist: {}",
		CANONICAL_ROLE_NAMES[4..].join(", ")
	)
}

/// Parse a requested delegate role into its canonical name and typed [`SwarmRole`].
///
/// `None` or blank input keeps the historical research default; every other
/// unrecognised name is rejected so typos cannot silently change tool access.
pub fn parse(raw: Option<&str>) -> Result<(&'static str, SwarmRole), Error> {
	let default = (SwarmRole::Research.as_str(), SwarmRole::Research);
	let Some(raw) = raw else {
		return Ok(default);
	};
	if raw.trim().is_empty() {
		return Ok(default);
	}
	canonical_role(raw)
		.map(|role| (role.as_str(), role))
		.ok_or_else(|| {
			format!(
				"unknown subagent role `{raw}`; expected {}",
				expected_roles()
			)
		})
		.map_err(Error::from)
}

/// Strictly parse a Convoy task role: `None`/blank defaults to `polecat`.
///
/// Convoy creation mutates persistent state, so every non-empty role must match a known
/// canonical name or alias before `create_convoy` touches the store. Unlike [`parse`],
/// the blank default is the mutating leaf role rather than read-only research.
pub fn parse_convoy(raw: Option<&str>) -> Result<SwarmRole, Error> {
	let Some(raw) = raw else {
		return Ok(SwarmRole::Polecat);
	};
	if raw.trim().is_empty() {
		return Ok(SwarmRole::Polecat);
	}
	canonical_role(raw)
		.ok_or_else(|| {
			format!(
				"unknown convoy task role `{raw}`; expected {}",
				expected_roles()
			)
		})
		.map_err(Error::from)
}

#[cfg(test)]
mod tests;
