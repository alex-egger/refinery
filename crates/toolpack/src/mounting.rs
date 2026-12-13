//! Giving a server the native tool a name stands for. A pack is names; a server takes tools.
//! The tools built in the crates below are mounted from here by [`builtin`]. The registry that
//! knows the rest is given once, as it is built, and whatever builds a server from names, the
//! swarm chiefly, mounts through it. So the swarm never has to know a `skill` from a `decide`.

use std::sync::{Arc, OnceLock};

use rig::tool::server::ToolServer;

pub mod builtin;

use builtin::ABOVE_TOOL_NAMES;

/// The native tool a name stands for, mounted on a server.
pub trait ToolMounting: Send + Sync {
	/// `server` with the native tool called `name` mounted on it, given back to go on mounting.
	/// A name no native tool has is a fault of the pack that asked: the mounting says so itself.
	fn mount(&self, server: ToolServer, name: &str) -> ToolServer;
}

static MOUNTING: OnceLock<Arc<dyn ToolMounting>> = OnceLock::new();

/// Give the mounting its registry. Said once, as the registry is built; a second call changes
/// nothing.
pub fn install(mounting: Arc<dyn ToolMounting>) {
	let _ = MOUNTING.set(mounting);
}

/// `server` with the native tool called `name` mounted on it. A tool built in a crate below is
/// mounted from [`builtin`] whoever was given; one of [`ABOVE_TOOL_NAMES`] needs the registry,
/// and before it is given there is nothing that can answer: that is a fault of the order the
/// session was built in, not of the name, and the session stops here.
pub fn mount(server: ToolServer, name: &str) -> ToolServer {
	match MOUNTING.get() {
		Some(mounting) => mounting.mount(server, name),
		None if ABOVE_TOOL_NAMES.contains(&name) => panic!(
			"`{name}` was to be mounted and no mounting was given: build the registry first"
		),
		None => builtin::mount_tool(server, name),
	}
}
