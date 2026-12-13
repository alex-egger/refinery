use std::env;
use std::process::Command;

use rsdk_v1::ProcExt;

fn main() {
	Command::which("thing");
	Command::which("python3");
	dbg!(env::var("PATH"), env::var("HOME"));
}
