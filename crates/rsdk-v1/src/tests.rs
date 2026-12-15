//! The crate's surface, each part on a tree of its own.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use regex::Regex;

use crate::{PathExt, ProcExt};

/// A directory under the temporary directory, removed when it goes out of scope.
struct Scratch(PathBuf);

impl Scratch {
	fn new() -> Self {
		static NEXT: AtomicUsize = AtomicUsize::new(0);
		let path = std::env::temp_dir().join(format!(
			"rsdk-{}-{}",
			std::process::id(),
			NEXT.fetch_add(1, Ordering::Relaxed)
		));
		fs::create_dir_all(&path).unwrap();
		Scratch(path)
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.0);
	}
}

/// `src/` with a Rust file and a note, over a `target/` the walker leaves out.
fn tree() -> Scratch {
	let root = Scratch::new();
	fs::create_dir(root.0.join("src")).unwrap();
	fs::create_dir(root.0.join("target")).unwrap();
	fs::write(root.0.join("src/lib.rs"), "fn main() {}\nfn other() {}\n").unwrap();
	fs::write(root.0.join("src/notes.md"), "hello\n").unwrap();
	fs::write(root.0.join("target/debug.log"), "fn hidden() {}\n").unwrap();
	root
}

#[test]
fn a_command_is_a_program_and_its_words() {
	let proc = Command::sh("  cargo   build --release  ");
	assert_eq!(proc.get_program(), "cargo");
	assert_eq!(proc.get_args().collect::<Vec<_>>(), ["build", "--release"]);
}

#[test]
fn an_empty_command_is_built_and_cannot_start() {
	let mut proc = Command::sh("  ");
	assert_eq!(proc.get_program(), "");
	assert!(proc.output().is_err());
}

#[cfg(unix)]
#[test]
fn a_pipe_needs_nothing_from_the_caller_but_the_second_command() {
	let output = Command::sh("echo rsdk")
		.pipe("cat")
		.unwrap()
		.output()
		.unwrap();
	assert!(output.status.success());
	assert_eq!(String::from_utf8_lossy(&output.stdout), "rsdk\n");
}

#[cfg(unix)]
#[test]
fn which_says_whether_a_program_is_on_the_path() {
	assert!(Command::which("sh").is_some());
	assert!(Command::which("no-such-program-rsdk").is_none());
}

#[test]
fn ls_lists_a_directory_without_descending() {
	let root = tree();
	let mut names: Vec<String> = root
		.0
		.ls()
		.unwrap()
		.into_iter()
		.map(|path| path.name().to_string())
		.collect();
	names.sort();
	assert_eq!(names, ["src", "target"]);
}

#[test]
fn walkdir_leaves_out_the_skipped_directories() {
	let root = tree();
	let mut names: Vec<String> = root
		.0
		.walkdir()
		.unwrap()
		.into_iter()
		.map(|path| path.name().to_string())
		.collect();
	names.sort();
	assert_eq!(names, ["lib.rs", "notes.md"]);
}

#[test]
fn find_and_grep_read_the_same_tree() {
	let root = tree();
	let rust = root.0.find(|path| path.ext() == "rs").unwrap();
	assert_eq!(rust.len(), 1);
	assert_eq!(rust[0].name(), "lib.rs");

	let hits = rust[0].grep(&Regex::new(r"fn \w+").unwrap()).unwrap();
	assert_eq!(hits, ["fn main", "fn other"]);
}

#[test]
fn home_is_found_or_said_to_be_missing() {
	assert!(PathBuf::home().is_ok());
	assert!(PathBuf::cwd().is_ok());
}

/// Nothing from the crate and nothing from `std::process` is in scope here, as neither would
/// be in a program that uses the macros.
mod nothing_imported {
	#[test]
	fn cmd_builds_commands_on_its_own() {
		let one = crate::cmd!(String::from("echo rsdk"));
		assert_eq!(one.get_program(), "echo");

		let two = crate::cmd!("echo one", "echo two");
		assert_eq!(two.len(), 2);
	}

	#[cfg(unix)]
	#[test]
	fn shx_runs_the_command_and_hands_back_its_status() {
		assert!(crate::shx!("true").unwrap().success());
	}

	#[test]
	fn include_dir_reads_every_file_into_a_map() {
		let root = super::tree();
		let files = crate::include_dir!(&root.0).unwrap();
		assert_eq!(files.len(), 2);
		assert_eq!(files[&root.0.join("src/notes.md")], "hello\n");
	}
}
