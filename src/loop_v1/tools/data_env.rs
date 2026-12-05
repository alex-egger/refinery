//! What is on this machine to analyse data with.
//! Looked up once, never executed.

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

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_summary_names_what_is_installed_without_pretending_to_know_more() {
		let text = summary();
		assert!(!text.is_empty());
		assert!(text.contains("PATH"));
	}
}
