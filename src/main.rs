use std::process::ExitCode;

fn main() -> ExitCode {
	refinery::install_tls_provider();
	refinery::cli::run()
}
