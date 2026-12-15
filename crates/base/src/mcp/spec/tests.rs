use super::*;

#[test]
fn browser_command_exposes_full_cdp_tool_catalog() {
	let command = &DEFAULT_MCP_SERVERS
		.iter()
		.find(|spec| spec.name == "cdp")
		.expect("built-in CDP MCP server")
		.command;
	assert!(!command.contains("--slim"));
	assert!(command.contains("--no-usage-statistics"));
}

/// Whether a package word pins an exact version, as `npx` and `uvx` read one: a `name@1.2.3`
/// for npm, a `name==1.2.3` where `uvx` reads it. A version is digits and dots only, so
/// `@latest` and a git branch are not pins.
fn pins_an_exact_version(package: &str) -> bool {
	package.contains("==")
		|| package.rsplit_once('@').is_some_and(|(_, version)| {
			!version.is_empty()
				&& version != "latest"
				&& version.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
		})
}

#[test]
fn every_built_in_server_that_runs_a_package_names_an_exact_version() {
	// A floating tag runs the package's next release as code into every session that turns the
	// server on, so each of the built-ins names the version it was read at.
	for spec in DEFAULT_MCP_SERVERS {
		let parts: Vec<&str> = spec.command.split_whitespace().collect();
		assert!(
			parts
				.first()
				.is_some_and(|runner| matches!(*runner, "npx" | "uvx")),
			"{}: a built-in server runs through npx or uvx, so a pin can name its version",
			spec.name
		);
		// The package is the first word after the runner that is not a flag: `npx -y pkg@1.2.3`,
		// `uvx pkg==1.2.3`, or `uvx --from pkg==1.2.3 cmd`.
		let package = parts
			.iter()
			.skip(1)
			.find(|part| !part.starts_with('-'))
			.expect("a package named after the runner");
		assert!(
			pins_an_exact_version(package),
			"{}: {} is not pinned to an exact version in `{}`",
			spec.name,
			package,
			spec.command
		);
	}
}

#[test]
fn the_built_in_servers_are_the_harness_own_not_a_project() {
	for spec in DEFAULT_MCP_SERVERS {
		assert_eq!(
			spec.origin,
			McpOrigin::BuiltIn,
			"{}: the built-in set is nobody's project file",
			spec.name
		);
	}
}
