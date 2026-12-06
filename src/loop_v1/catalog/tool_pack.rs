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

use rig::tool::server::ToolServer;
#[cfg(test)]
use rig::tool::server::ToolServerHandle;

use crate::loop_v1::swarm::SwarmRole;
#[cfg(test)]
use crate::loop_v1::swarm::delegate;
use crate::loop_v1::swarm::specialists::{
	for_each_specialist, pack_kind_enum, pack_specialist_match,
};
#[cfg(test)]
use crate::loop_v1::swarm::{EscalateBlocker, orchestrate::SwarmOrchestrate};
#[cfg(test)]
use crate::loop_v1::tools::{code_context, find_symbol, fs_read, grep, outline, pdf, web};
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
use security::{BLUE_TEAM_TOOLS, CYBER_TOOLS};

/// Inputs that fully determine a compiled pack (no ambient state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolPackRequest {
	pub role: String,
	pub depth: usize,
	pub max_depth: usize,
	/// Whether this caller may expose delegation tools; defaults to `true` for legacy callers.
	pub may_delegate: bool,
}

impl ToolPackRequest {
	pub(crate) fn new(role: &str, depth: usize, max_depth: usize) -> Self {
		Self {
			role: role.to_string(),
			depth,
			max_depth,
			may_delegate: true,
		}
	}

	/// Compile with an explicit delegation capability (e.g. a frozen launch envelope).
	pub(crate) fn with_may_delegate(mut self, may_delegate: bool) -> Self {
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
pub(crate) struct CompiledToolPack {
	pub kind: ToolPackKind,
	pub names: &'static [&'static str],
}
/// Compile a request into a deterministic pack.
///
/// `SwarmRole::parse` keeps every canonical name and alias on the same path;
/// the depth ceiling demotes orchestration roles to the research sandbox while
/// mutation-capable workers keep their write tools, and each specialist gets
/// the pack built for it.
pub(crate) fn compile(request: &ToolPackRequest) -> CompiledToolPack {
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

impl CompiledToolPack {
	/// Mount the compiled names, in order, onto a fresh recursion-free server. For the tests.
	#[cfg(test)]
	pub(crate) fn build_server(&self) -> ToolServerHandle {
		let mut server = ToolServer::new();
		for &name in self.names {
			server = mount_tool(server, name);
		}
		server.run()
	}
}

/// ToolServer accepts typed tools, not names: map each compiled static name
/// back to its native tool type without unsafe casts or borrowed registrations.
pub(crate) fn mount_tool(server: ToolServer, name: &str) -> ToolServer {
	// The list in `registry` mounts each native tool by comparing its `NAME`, so a tool
	// is added there and nowhere else. The `root_only` four get no arm, exactly as at
	// base: they fall through to the `unreachable!` below.
	macro_rules! pack_mount {
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ] root_only($t:path) , $($rest:tt)*) => {
			pack_mount!($recv, $cmp, [ $($ifs)* ] $($rest)*)
		};
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ] $scope:ident($t:path) , $($rest:tt)*) => {
			pack_mount!($recv, $cmp, [ $($ifs)* if $cmp == <$t as rig::tool::Tool>::NAME { $recv.tool($t) } else ] $($rest)*)
		};
		($recv:tt, $cmp:tt, [ $($ifs:tt)* ]) => {
			$($ifs)* { unreachable!("unmapped native tool name: {}", $cmp) }
		};
	}
	native_tools!(pack_mount, server, name)
}

#[cfg(test)]
mod tests;
