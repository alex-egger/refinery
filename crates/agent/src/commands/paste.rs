//! `/paste`: an image from the system clipboard, to go with the next prompt.

use refinery_base::{Result, dotenv::Provider};
use refinery_image::clipboard::ClipboardImage;
use refinery_tui::cards::{body, dim};
use refinery_tui::{Composer, FrontEnd};

const USAGE: &str = "/paste · /paste drop";

/// What `/paste` does, decided before anything is read.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
	/// Read the clipboard and attach what it holds.
	Read,
	/// Forget the images waiting with the draft.
	Drop,
	/// Show a note instead.
	Note {
		title: &'static str,
		text: String,
		error: bool,
	},
}

fn plan(arg: &str, provider: Provider) -> Plan {
	match arg.trim() {
		"" => {}
		"drop" | "clear" => return Plan::Drop,
		other => {
			return Plan::Note {
				title: "/paste",
				text: format!("{other} is not something /paste takes\nusage: {USAGE}"),
				error: true,
			};
		}
	}
	// The model on this machine reads text only, so there is nothing an image could go to. Saved
	// in the workspace instead, `image_read` reads it, and fetches the vision model on its first
	// call.
	match provider {
		Provider::Local => Plan::Note {
			title: "no image",
			text: "the model on this machine reads text only, so an image cannot go with a prompt; save the picture in the workspace and ask for image_read"
				.to_string(),
			error: false,
		},
		_ => Plan::Read,
	}
}

/// What is said once the images waiting with the draft have been forgotten.
fn drop_note(dropped: usize) -> String {
	if dropped == 0 {
		"there was no image waiting".to_string()
	} else {
		format!("{dropped} dropped: nothing goes with the next prompt")
	}
}

pub(crate) async fn handle_paste_command(
	arg: &str,
	tui: &mut dyn FrontEnd,
	composer: &mut Composer,
	provider: Provider,
) -> Result<()> {
	match plan(arg, provider) {
		Plan::Read => {}
		Plan::Drop => {
			return tui.commit_note_line(
				"images",
				vec![dim(drop_note(composer.drop_attachments()))],
			);
		}
		Plan::Note { title, text, error } => {
			return if error {
				tui.commit_error(&text)
			} else {
				tui.commit_note_line(title, vec![dim(text)])
			};
		}
	}
	// A program is started and waited for, so the clipboard is read off the loop's thread. A
	// read that fails is a card, not a crash: an `Err` out of a slash command is fatal to the
	// terminal.
	let image = match tokio::task::spawn_blocking(ClipboardImage::read).await {
		Ok(Ok(image)) => image,
		Ok(Err(error)) => {
			return tui.commit_error(&format!("reading the clipboard failed: {error}"));
		}
		Err(error) => {
			return tui.commit_error(&format!("reading the clipboard failed: {error}"));
		}
	};
	let described = image.describe();
	composer.attach(image);
	tui.commit_note_line(
		"image attached",
		vec![
			body(described),
			dim("  goes with the next prompt · /paste drop"),
		],
	)
}

#[cfg(test)]
mod tests;
