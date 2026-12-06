//! The `boot` layer: the kernel running against the newest installed, the kernel's command
//! line, Secure Boot's state and lockdown, and the loaded modules that do not come from the
//! kernel's own directory.
//!
//! The command line and the module list come from `/proc`; the running kernel from
//! `/proc/sys`; Secure Boot from `mokutil` where it is installed; lockdown from sysfs. Nothing
//! here unloads, stops or changes a module: a loaded module is named, never touched.

use std::collections::BTreeSet;
use std::path::Path;

use super::common::{Cmd, Layer};

/// `mokutil --sb-state`, where it is installed. The machine Secure Boot state is one line.
fn mokutil_cmd() -> Cmd {
	Cmd::new(
		"mokutil (the Secure Boot state)",
		"/usr/bin/mokutil",
		&["--sb-state"],
		10,
	)
}

/// The version of the kernel running now, from `/proc/sys/kernel/osrelease`.
pub(super) fn running_kernel() -> String {
	std::fs::read_to_string("/proc/sys/kernel/osrelease")
		.map(|text| text.trim().to_string())
		.unwrap_or_default()
}

/// The versions of the kernels installed, from the directories under `/usr/lib/modules`. A
/// version string without a `.` is not a kernel directory and is left out.
pub(super) fn installed_kernels() -> Vec<String> {
	let mut out = Vec::new();
	if let Ok(entries) = std::fs::read_dir("/usr/lib/modules") {
		for entry in entries.filter_map(Result::ok) {
			let name = entry.file_name().to_string_lossy().to_string();
			if name.matches('.').count() >= 2 && entry.path().is_dir() {
				out.push(name);
			}
		}
	}
	out.sort();
	out
}

/// The kernel's command line, which is one of the few things whose whole content is shown: it
/// says what the boot loader handed the kernel.
pub(super) fn kernel_command_line() -> Option<String> {
	std::fs::read_to_string("/proc/cmdline")
		.ok()
		.map(|text| text.trim().to_string())
}

/// The lockdown state, `none` `integrity` or `confidentiality`, marked by which is in force.
pub(super) fn lockdown() -> Option<String> {
	std::fs::read_to_string("/sys/kernel/security/lockdown")
		.ok()
		.map(|text| text.trim().to_string())
}

/// The names of the loaded modules, from `/proc/modules`.
pub(super) fn loaded_modules(text: &str) -> Vec<String> {
	text.lines()
		.filter_map(|line| line.split_whitespace().next())
		.map(str::to_string)
		.collect()
}

/// The file names of the modules the running kernel ships, from one walk of its `kernel`
/// directory. A loaded module whose file is not among them comes from somewhere else.
fn in_tree(running: &str) -> BTreeSet<String> {
	let mut names = BTreeSet::new();
	let mut stack = vec![Path::new("/usr/lib/modules").join(running).join("kernel")];
	while let Some(dir) = stack.pop() {
		let Ok(entries) = std::fs::read_dir(&dir) else {
			continue;
		};
		for entry in entries.filter_map(Result::ok) {
			let path = entry.path();
			if path.is_dir() {
				stack.push(path);
			} else {
				let name = entry.file_name().to_string_lossy().to_string();
				let stem = name
					.strip_suffix(".ko")
					.or_else(|| name.strip_suffix(".ko.xz"))
					.or_else(|| name.strip_suffix(".ko.zst"))
					.or_else(|| name.strip_suffix(".ko.gz"));
				if let Some(stem) = stem {
					names.insert(stem.to_string());
				}
			}
		}
	}
	names
}

/// The layer's rows: the kernel against what is installed, the command line, Secure Boot,
/// lockdown, and the loaded modules that do not come from the kernel's own tree.
pub(super) async fn read() -> Layer {
	let mut layer = Layer::new("boot");
	let running = running_kernel();
	let installed = installed_kernels();
	if running.is_empty() {
		layer
			.gaps
			.push("/proc/sys/kernel/osrelease was not readable".to_string());
	} else {
		let newest = installed.last();
		if newest.is_some_and(|newest| newest.as_str() != running.as_str()) {
			layer.rows.push(format!(
				"! kernel {running} is running; {} is installed: a reboot is pending",
				newest.unwrap_or(&running)
			));
		} else {
			layer.rows.push(format!(
				"kernel {running} is running, and it is the newest installed"
			));
		}
	}
	match kernel_command_line() {
		Some(line) => layer.rows.push(format!("kernel command line: {line}")),
		None => layer
			.gaps
			.push("/proc/cmdline was not readable".to_string()),
	}
	let mokutil = super::common::run(&mokutil_cmd()).await;
	if mokutil.ran {
		let state = mokutil
			.text
			.lines()
			.map(str::trim)
			.find(|line| !line.is_empty())
			.unwrap_or("unreadable");
		layer.rows.push(format!("Secure Boot: {state}"));
	} else {
		layer.gaps.push(mokutil.gap(&mokutil_cmd()));
	}
	match lockdown() {
		Some(state) => layer.rows.push(format!("lockdown: {state}")),
		None => layer.gaps.push(
			"/sys/kernel/security/lockdown is not readable here: securityfs is not mounted, \
			 or this account may not read it"
				.to_string(),
		),
	}
	if running.is_empty() {
		layer.gaps.push(
			"the loaded modules are not read: the running kernel is unknown".to_string(),
		);
	} else {
		let modules = std::fs::read_to_string("/proc/modules");
		match modules {
			Ok(text) => {
				let loaded = loaded_modules(&text);
				let tree = in_tree(&running);
				let mut out_of_tree: Vec<&String> =
					loaded.iter().filter(|name| !tree.contains(*name)).collect();
				out_of_tree.sort();
				for name in &out_of_tree {
					layer.rows.push(format!(
						"! module {name} is loaded and the kernel's own tree has no file for it"
					));
				}
				layer.rows.push(format!(
					"{} module(s) loaded, {} from elsewhere",
					loaded.len(),
					out_of_tree.len()
				));
			}
			Err(_) => layer
				.gaps
				.push("/proc/modules was not readable".to_string()),
		}
	}
	layer.said = "the kernel, its command line, Secure Boot, lockdown, and the loaded modules"
		.to_string();
	layer.capped(super::common::TABLE_ROWS);
	layer
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn module_lists_are_read_one_name_a_line() {
		let text = "nvidia_drm 122880 1 - Live 0x0000000000000000\n\
			nvidia 6266880 2 nvidia_drm,- Live 0x0000000000000000\n\
			btrfs 1941504 0 - Live 0x0000000000000000\n";
		assert_eq!(loaded_modules(text), ["nvidia_drm", "nvidia", "btrfs"]);
		assert!(loaded_modules("").is_empty());
	}
}
