//! Images read from the clipboard, waiting in the draft to go with the next prompt.

use ratatui::{
	style::Style,
	text::{Line, Span},
};

use crate::tui::cards::{accent, body};
use crate::{
	clipboard::ClipboardImage,
	tui::{composer::Composer, theme::TEXT_DIM},
};

/// How many images a prompt carries at most; past it the earliest make way.
const MOST: usize = 6;

impl Composer {
	/// An image to go with the next prompt sent from this draft.
	pub(crate) fn attach(&mut self, image: ClipboardImage) {
		self.attachments.push(image);
		if self.attachments.len() > MOST {
			let stale = self.attachments.len() - MOST;
			self.attachments.drain(..stale);
		}
	}

	#[cfg(test)]
	pub(crate) fn attachment_count(&self) -> usize {
		self.attachments.len()
	}

	/// The images waiting here, leaving none behind: the prompt being started takes them.
	pub(crate) fn take_attachments(&mut self) -> Vec<ClipboardImage> {
		std::mem::take(&mut self.attachments)
	}

	/// Forget the images waiting here, and say how many there were.
	pub(crate) fn drop_attachments(&mut self) -> usize {
		let dropped = self.attachments.len();
		self.attachments.clear();
		dropped
	}

	/// The deck's line for the images waiting here, when there are any.
	pub(crate) fn attachment_line(&self) -> Option<Line<'static>> {
		if self.attachments.is_empty() {
			return None;
		}
		let dim = Style::default().fg(TEXT_DIM);
		let count = self.attachments.len();
		let name = if count == 1 {
			"▣ image ".to_string()
		} else {
			format!("▣ {count} images ")
		};
		let sizes = self
			.attachments
			.iter()
			.map(ClipboardImage::describe)
			.collect::<Vec<_>>()
			.join(", ");
		let goes = if count == 1 { "goes" } else { "go" };
		Some(Line::from(vec![
			accent("▍ "),
			body(name),
			Span::styled(format!("· {sizes} "), dim),
			Span::styled(format!("· {goes} with the next prompt · /paste drop"), dim),
		]))
	}
}

#[cfg(test)]
mod tests;
