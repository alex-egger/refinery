use std::path::PathBuf;
use std::process::Command;

use rsdk_v1::{PathExt, ProcExt, Result};

fn main() -> Result<()> {
	for program in ["thing", "python3"] {
		match Command::which(program) {
			Some(_) => println!("{program} is on the PATH"),
			None => println!("{program} was not found"),
		}
	}
	let home = PathBuf::home()?;
	let cwd = PathBuf::cwd()?;
	println!("home: {}", home.display());
	println!("cwd: {}", cwd.display());
	Ok(())
}
