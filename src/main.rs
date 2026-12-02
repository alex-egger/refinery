use loop_engineering::loop_v1::AgentLoop;
use std::process::ExitCode;

fn main() -> ExitCode {
	let args: Vec<String> = std::env::args().collect();
	if args.len() > 1 && args[1] == "lab-agent" {
		let code = AgentLoop::run_lab_agent_cli();
		return ExitCode::from(code as u8);
	}
	if args.len() > 1 && args[1] == "lab" {
		let code = AgentLoop::run_lab_cli(&args[2..]);
		return ExitCode::from(code as u8);
	}
	if args.len() > 1 {
		match args[1].as_str() {
			"headless" | "swarm" => {
				return loop_engineering::loop_v1::headless::run_swarm_cli(&args[2..]);
			}
			"proofpatch" => {
				return loop_engineering::loop_v1::proofpatch::run_proofpatch_cli(&args[2..]);
			}
			"--help" | "-h" | "help" => {
				println!(
					"loop-engineering\n  loop-engineering headless --help\n  loop-engineering swarm --help\n  loop-engineering proofpatch --help\n  loop-engineering lab --help"
				);
				return ExitCode::SUCCESS;
			}
			other => {
				eprintln!("Unrecognized command: {other}");
				eprintln!(
					"Use loop-engineering lab --help or run without arguments for the TUI."
				);
				return ExitCode::FAILURE;
			}
		}
	}
	if let Err(err) = AgentLoop::run() {
		eprintln!("error: {err}");
		ExitCode::FAILURE
	} else {
		ExitCode::SUCCESS
	}
}
