//! `/paste`: an image from the system clipboard, to go with the next prompt.

use ratatui::{style::Style, text::Span};

use crate::{
	Result,
	loop_v1::{
		clipboard::ClipboardImage,
		dotenv::Provider,
		tui::{
			Composer, InlineTui,
			theme::{TEXT_BODY, TEXT_DIM},
		},
	},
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
			text: if crate::loop_v1::models::vision_here() {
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

pub(in crate::loop_v1::agent) async fn handle_paste_command(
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
				vec![Span::styled(
					drop_note(composer.drop_attachments()),
					Style::default().fg(TEXT_DIM),
				)],
			);
		}
		Plan::Note { title, text, error } => {
			return if error {
				tui.commit_error(&text)
			} else {
				tui.commit_note_line(
					title,
					vec![Span::styled(text, Style::default().fg(TEXT_DIM))],
				)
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
			Span::styled(described, Style::default().fg(TEXT_BODY)),
			Span::styled(
				"  goes with the next prompt · /paste drop",
				Style::default().fg(TEXT_DIM),
			),
		],
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn note(plan: Plan) -> (&'static str, String, bool) {
		let Plan::Note { title, text, error } = plan else {
			panic!("it would read the clipboard, or drop what waits");
		};
		(title, text, error)
	}

	#[test]
	fn paste_reads_unless_told_to_drop_or_there_is_nothing_an_image_could_go_to() {
		assert_eq!(plan("", Provider::Compatible), Plan::Read);
		assert_eq!(plan("", Provider::OpenAi), Plan::Read);
		assert_eq!(plan("drop", Provider::Compatible), Plan::Drop);
		assert_eq!(plan(" clear ", Provider::Local), Plan::Drop);
		assert_eq!(drop_note(2), "2 dropped: nothing goes with the next prompt");
		assert_eq!(drop_note(0), "there was no image waiting");

		let (title, text, error) = note(plan("image.png", Provider::Compatible));
		assert_eq!(title, "/paste");
		assert!(error);
		assert!(text.ends_with("usage: /paste · /paste drop"), "{text}");

		// The model on this machine reads text only: nothing went wrong, there is just nothing
		// an image could go to.
		let (title, _, error) = note(plan("", Provider::Local));
		assert_eq!(title, "no image");
		assert!(!error);
	}
}
