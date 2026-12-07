//! The address of the model server on this machine: its port, and the URL a client talks to.

/// The port the server is looked for on, and started on. `REFINERY_LOCAL_PORT` moves it.
pub const DEFAULT_PORT: u16 = 18421;

/// The port for the server on this machine.
pub fn port() -> u16 {
	std::env::var("REFINERY_LOCAL_PORT")
		.ok()
		.and_then(|value| value.trim().parse().ok())
		.unwrap_or(DEFAULT_PORT)
}

/// `http://127.0.0.1:<port>/v1`: where a client talks to the server.
pub fn base_url() -> String {
	format!("http://127.0.0.1:{}/v1", port())
}

/// The port the vision model is looked for on, and started on: one above the chat model's, unless
/// moving that one leaves no room, when it is this.
pub const DEFAULT_VISION_PORT: u16 = 18422;

/// The port for the vision model on this machine.
pub fn vision_port() -> u16 {
	port().checked_add(1).unwrap_or(DEFAULT_VISION_PORT)
}

/// `http://127.0.0.1:<vision port>/v1`: where a client talks to the vision model.
pub fn vision_base_url() -> String {
	format!("http://127.0.0.1:{}/v1", vision_port())
}
