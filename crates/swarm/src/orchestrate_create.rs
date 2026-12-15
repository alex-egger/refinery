//! Shared finalizer for Convoy creation paths (`create` and `formula`).

use serde_json::json;

use super::{convoy::Convoy, orchestrate::render_convoy, runtime::dispatch_ready_wave};
use refinery_base::Error;
use refinery_base::dotenv::Env;
use refinery_base::error::Context as _;

/// Render the freshly created Convoy, optionally dispatching its first ready wave.
pub(crate) async fn finish_create(
	convoy: Convoy,
	dispatch: bool,
	json_output: bool,
) -> Result<String, Error> {
	if !dispatch {
		return if json_output {
			serde_json::to_string_pretty(&json!({
				"convoy": convoy,
				"dispatch": "not requested",
			}))
			.map_err(|error| error.to_string())
			.map_err(Error::from)
		} else {
			Ok(format!(
				"{}\nCreated without dispatch; call action=dispatch when ready.",
				render_convoy(&convoy)
			))
		};
	}

	let env = Env::new().context("env error")?;
	let report = dispatch_ready_wave(&env, &convoy.id).await?;

	if json_output {
		serde_json::to_string_pretty(&json!({
			"convoy": convoy,
			"dispatch": report,
		}))
		.map_err(|error| error.to_string())
		.map_err(Error::from)
	} else {
		Ok(format!("{}\n\n{}", render_convoy(&convoy), report))
	}
}
