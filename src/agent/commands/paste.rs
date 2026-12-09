//! `/paste`: an image from the system clipboard, to go with the next prompt.

use crate::tui::cards::{body, dim};
use crate::{
	Result,
	clipboard::ClipboardImage,
	dotenv::Provider,
	tui::{Composer, InlineTui},
};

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
	// The model on this machine reads text only, so there is nothing an image could go to.
	match provider {
		Provider::Local => Plan::Note {
			title: "no image",
			text: if crate::models::vision_here() {
				"the model on this machine reads text only, so an image cannot go with a prompt; save the picture in the workspace and ask for image_read"
			} else {
				"the model on this machine reads text only, so an image cannot go with a prompt"
			}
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

pub(in crate::agent) async fn handle_paste_command(
	arg: &str,
	tui: &mut InlineTui,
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
