use refinery::loop_v1::AgentLoop;
use std::process::ExitCode;

fn main() -> ExitCode {
	refinery::install_tls_provider();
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
				return refinery::loop_v1::headless::run_swarm_cli(&args[2..]);
			}
			"memory" => {
				return refinery::loop_v1::run_memory_cli(&args[2..]);
			}
			"wargame" => {
				return refinery::loop_v1::run_wargame_cli(&args[2..]);
			}
			"proofpatch" => {
				return refinery::loop_v1::proofpatch::run_proofpatch_cli(&args[2..]);
			}
			"bench" => {
				let code = refinery::loop_v1::bench::run_bench_cli(&args[2..]);
				return ExitCode::from(code as u8);
			}
			"--help" | "-h" | "help" => {
				println!(
					"refinery\n  refinery headless --help\n  refinery swarm --help\n  refinery proofpatch --help\n  refinery lab --help\n  refinery bench --help\n  refinery memory --help\n  refinery wargame --help"
				);
				return ExitCode::SUCCESS;
			}
			other => {
				eprintln!("Unrecognized command: {other}");
				eprintln!("Use refinery lab --help or run without arguments for the TUI.");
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
