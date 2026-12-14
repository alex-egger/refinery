//! The window binary: the TLS provider first, then the page, and `--smoke` for a run that
//! exits by itself once the page is up.

use std::sync::atomic::Ordering;

use refinery_gui::{SMOKE, page};

fn main() {
	refinery_base::install_tls_provider();

	let mut smoke = false;
	for argument in std::env::args().skip(1) {
		if argument == "--smoke" {
			smoke = true;
		} else {
			eprintln!("refinery-gui: unknown argument {argument}; the only one is --smoke");
			std::process::exit(2);
		}
	}
	SMOKE.store(smoke, Ordering::Relaxed);
	println!("refinery-gui: launching the window");

	dioxus_native::launch(page::app);
}
