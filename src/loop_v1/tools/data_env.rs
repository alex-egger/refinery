//! What is on this machine to analyse data with, to review a system's security with, and to
//! review Rust and Python with. Looked up once, never executed.

use std::path::Path;
use std::sync::LazyLock;

/// Which data tools are on `PATH`.
#[derive(Debug, Default)]
pub(crate) struct DataEnv {
	/// `python3`, else `python`, else none.
	pub python: Option<&'static str>,
	pub uv: bool,
	pub polars_cli: bool,
}

pub(crate) static DATA_ENV: LazyLock<DataEnv> = LazyLock::new(detect);

/// The scanners a cyber review can run when the user has them.
const SCANNERS: &[&str] = &["nmap", "nuclei", "semgrep", "grype", "trufflehog", "whois"];

/// The defensive host tools a blue team read can run when the user has them: the scanners,
/// the integrity checkers and the boot-state readers.
const DEFENSE_TOOLS: &[&str] = &[
	"clamscan",
	"rkhunter",
	"chkrootkit",
	"lynis",
	"aide",
	"osquery",
	"arch-audit",
	"debsums",
	"rpm",
	"mokutil",
	"bootctl",
	"efibootmgr",
];

/// What a Rust review can run when the user has it.
const RUST_TOOLS: &[&str] = &[
	"rustc",
	"cargo",
	"cargo-clippy",
	"rustfmt",
	"cargo-miri",
	"cargo-fuzz",
	"rust-analyzer",
	"sccache",
];

/// What a Python review can run when the user has it.
const PYTHON_TOOLS: &[&str] = &[
	"python3", "uv", "ruff", "mypy", "pyright", "pytest", "poetry", "py-spy",
];

fn on_path(name: &str) -> bool {
	std::env::var_os("PATH")
		.is_some_and(|path| std::env::split_paths(&path).any(|dir| is_program(&dir, name)))
}

fn is_program(dir: &Path, name: &str) -> bool {
	let direct = dir.join(name);
	#[cfg(windows)]
	{
		if direct.is_file() {
			return true;
		}
		[".exe", ".cmd", ".bat"]
			.iter()
			.any(|ext| dir.join(format!("{name}{ext}")).is_file())
	}
	#[cfg(not(windows))]
	{
		direct.is_file()
	}
}

fn detect() -> DataEnv {
	let python = if on_path("python3") {
		Some("python3")
	} else if on_path("python") {
		Some("python")
	} else {
		None
	};
	DataEnv {
		python,
		uv: on_path("uv"),
		polars_cli: on_path("polars"),
	}
}

/// One or two sentences for a prompt: what there is, and the command to reach for.
pub(crate) fn summary() -> String {
	let env = &*DATA_ENV;
	let Some(python) = env.python else {
		return "no Python is on PATH here; say so when a task needs one".to_string();
	};
	let mut text = format!("`{python}` is on PATH");
	if env.polars_cli {
		text.push_str(", and so is the `polars` CLI");
	}
	text.push_str(
		". Whether pandas or polars import there is not known: try, and read the error.",
	);
	if env.uv {
		text.push_str(&format!(
			" `uv` is on PATH, so `uv run --with polars --with pandas {python} -` needs no install (it downloads the packages the first time)."
		));
	}
	text
}

/// One sentence for a prompt: which of the tools are on `PATH`, and which are not. Nothing is
/// run to find out.
fn installed(tools: &[&str]) -> String {
	let found: Vec<&str> = tools.iter().copied().filter(|name| on_path(name)).collect();
	let missing: Vec<&str> = tools
		.iter()
		.copied()
		.filter(|name| !found.contains(name))
		.collect();
	if found.is_empty() {
		format!(
			"none of {} is on PATH. One installed elsewhere can still be run by its full path",
			tools.join(", ")
		)
	} else if missing.is_empty() {
		format!("{} are on PATH", found.join(", "))
	} else {
		format!(
			"{} are on PATH, and {} are not. One installed elsewhere can still be run by its full path",
			found.join(", "),
			missing.join(", ")
		)
	}
}

/// Which scanners are installed, for the cyber specialist's prompt.
pub(crate) fn security_summary() -> String {
	installed(SCANNERS)
}

/// Which defensive host tools are installed, for the blue team analyst's prompt: the
/// scanners, the integrity checkers and the boot-state readers. Looked up, never run.
pub(crate) fn defense_summary() -> String {
	installed(DEFENSE_TOOLS)
}

/// Which Rust tools are installed, for the Rust expert's prompt.
pub(crate) fn rust_summary() -> String {
	installed(RUST_TOOLS)
}

/// Which Python tools are installed, for the Python expert's prompt, and under what name Python
/// itself is reached.
pub(crate) fn python_summary() -> String {
	let mut text = installed(PYTHON_TOOLS);
	if let Some(python) = DATA_ENV.python.filter(|name| *name != "python3") {
		text.push_str(&format!(" Python is on PATH as `{python}`"));
	}
	text
}

/// Which Rust tools and which Python tools are installed, in one sentence, for the
/// first-principles engineer's prompt: the problem it is given may be in either language.
pub(crate) fn rust_and_python_summary() -> String {
	installed(&[RUST_TOOLS, PYTHON_TOOLS].concat())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_summary_names_what_is_installed_without_pretending_to_know_more() {
		let text = summary();
		assert!(!text.is_empty());
		assert!(text.contains("PATH"));
	}

	#[test]
	fn every_tool_is_named_whichever_are_installed() {
		for (text, tools) in [
			(security_summary(), SCANNERS),
			(defense_summary(), DEFENSE_TOOLS),
			(rust_summary(), RUST_TOOLS),
			(python_summary(), PYTHON_TOOLS),
		] {
			assert!(text.contains("PATH"), "{text}");
			for name in tools {
				assert!(text.contains(name), "{name} missing from: {text}");
			}
		}
	}
}
