//! Deterministic Tool-Pack Compiler: role + depth requests become static native tool names.
//!
//! Compilation is pure: it reads only the supplied request and the existing
//! [`SwarmRole`] predicates. No config, ambient task context, or tool-server
//! state is consulted here, so equal requests always compile to equal packs.

mod defense;
mod general;
mod hardware;
mod policy;
mod security;

use defense::{
	AERIAL_TOOLS, AEROSPACE_TOOLS, AIR_SUPREMACY_TOOLS, ARSENAL_OS_TOOLS, COUNTERINTEL_TOOLS,
	DEFENSE_TOOLS, DEFENSIVE_TOOLS, DRONE_TOOLS, HUNTER_TOOLS, INDUSTRY_TOOLS,
	KILL_CHAIN_TOOLS, LAND_TOOLS, LOGISTICS_TOOLS, LOITERING_TOOLS, MARITIME_TOOLS,
	MISSILE_TOOLS, RADAR_TOOLS, SONAR_TOOLS, STEALTH_TOOLS, SURVEILLANCE_TOOLS, TACTICS_TOOLS,
};
use general::{
	ANALYST_TOOLS, CFO_TOOLS, COLLECTOR_TOOLS, FIRST_PRINCIPLES_TOOLS, INCENTIVES_TOOLS,
	LEAD_TOOLS, MANUFACTURING_TOOLS, OSINT_TOOLS, POLECAT_TOOLS, PYTHON_TOOLS, QUANT_TOOLS,
	RESEARCH_TOOLS, RUST_TOOLS,
};
use hardware::{BUILD_CHAIN_TOOLS, HARDWARE_TOOLS, MUNITIONS_TOOLS, SMALL_ARMS_TOOLS};
use policy::{GEOPOLITICS_TOOLS, INFRASTRUCTURE_TOOLS, LEGAL_TOOLS};
use refinery_base::SwarmRole;
use refinery_base::specialists::{for_each_specialist, pack_kind_enum, pack_specialist_match};
use security::{BLUE_TEAM_TOOLS, CYBER_TOOLS};

/// Inputs that fully determine a compiled pack (no ambient state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolPackRequest {
	pub role: String,
	pub depth: usize,
	pub max_depth: usize,
	/// Whether this caller may expose delegation tools; defaults to `true` for legacy callers.
	pub may_delegate: bool,
}

impl ToolPackRequest {
	pub fn new(role: &str, depth: usize, max_depth: usize) -> Self {
		Self {
			role: role.to_string(),
			depth,
			max_depth,
			may_delegate: true,
		}
	}

	/// Compile with an explicit delegation capability (e.g. a frozen launch envelope).
	pub fn with_may_delegate(mut self, may_delegate: bool) -> Self {
		self.may_delegate = may_delegate;
		self
	}
}

// The whole pack-kind enum, generated from the one specialist list: the three tier kinds
// below, then one sandbox per specialist from `swarm::specialists`.
for_each_specialist!(pack_kind_enum,
{
	Lead,
	Polecat,
	Research,
});

/// A compiled, ordered list of native tool names with no server state attached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledToolPack {
	pub kind: ToolPackKind,
	pub names: &'static [&'static str],
}
/// Compile a request into a deterministic pack.
///
/// `SwarmRole::parse` keeps every canonical name and alias on the same path;
/// the depth ceiling demotes orchestration roles to the research sandbox while
/// mutation-capable workers keep their write tools, and each specialist gets
/// the pack built for it.
pub fn compile(request: &ToolPackRequest) -> CompiledToolPack {
	let role = SwarmRole::parse(&request.role);
	let (kind, names) =
		if request.may_delegate && role.can_orchestrate(request.depth, request.max_depth) {
			(ToolPackKind::Lead, LEAD_TOOLS)
		} else if role.mutates_workspace() {
			(ToolPackKind::Polecat, POLECAT_TOOLS)
		} else {
			// Each specialist to its own sandbox, from the one list; every other role reads.
			for_each_specialist!(pack_specialist_match, role)
		};
	CompiledToolPack { kind, names }
}

#[cfg(test)]
mod tests;
