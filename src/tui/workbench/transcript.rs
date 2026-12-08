//! Buffered transcript storage for a single session/tab.
//!
//! The newest rows of the session on screen live here until they no longer fit in the
//! transcript window; [`TranscriptBuffer::split_front`] hands the overflow back to the caller,
//! which writes it into the terminal's own scrollback.

use std::collections::VecDeque;

use ratatui::buffer::Cell;

use super::{TRANSCRIPT_CAP, transcript};

/// A per-session ring of the most recent committed rows.
#[derive(Debug, Default, Clone)]
pub struct TranscriptBuffer {
	rows: VecDeque<Vec<Cell>>,
}

impl TranscriptBuffer {
	#[cfg(test)]
	pub fn new() -> Self {
		Self::default()
	}

	pub fn len(&self) -> usize {
		self.rows.len()
	}

	/// The newest row is blank, or nothing has been committed yet.
	pub fn ends_blank(&self) -> bool {
		self.rows.back().is_none_or(|row| row.is_empty())
	}

	/// Append a row, dropping the oldest when the fixed cap is exceeded.
	pub fn push(&mut self, row: Vec<Cell>) {
		if self.rows.len() == transcript::CAP {
			self.rows.pop_front();
		}
		self.rows.push_back(row);
	}

	/// Remove and return the oldest `n` rows.
	pub fn split_front(&mut self, n: usize) -> Vec<Vec<Cell>> {
		let n = n.min(self.rows.len());
		self.rows.drain(..n).collect()
	}

	/// Most recent `max_rows` rows, clipped to `width` cells per row.
	pub fn tail_rows(&self, width: usize, max_rows: usize) -> Vec<Vec<Cell>> {
		let skip = self.rows.len().saturating_sub(max_rows);
		self.rows
			.iter()
			.skip(skip)
			.map(|row| row.iter().take(width).cloned().collect())
			.collect()
	}
}

pub(super) const CAP: usize = TRANSCRIPT_CAP;

#[cfg(test)]
mod tests {
	use super::*;

	fn row(text: &str) -> Vec<Cell> {
		text.chars().map(Cell::from).collect()
	}

	#[test]
	fn transcript_buffer_caps_at_512_rows_and_keeps_newest() {
		let mut buf = TranscriptBuffer::new();
		for i in 0..(TRANSCRIPT_CAP + 10) {
			buf.push(row(&format!("row-{i}")));
		}
		assert_eq!(buf.len(), TRANSCRIPT_CAP);
		let tail = buf.tail_rows(16, TRANSCRIPT_CAP);
		assert_eq!(tail[0], row("row-10"));
		assert_eq!(tail[TRANSCRIPT_CAP - 1], row("row-521"));
	}

	#[test]
	fn split_front_returns_the_oldest_rows_and_keeps_the_rest() {
		let mut buf = TranscriptBuffer::new();
		for text in ["a", "b", "c", "d"] {
			buf.push(row(text));
		}
		let gone = buf.split_front(usize::MAX);
		assert_eq!(gone.len(), 4);
		assert!(buf.split_front(3).is_empty());
		assert!(buf.tail_rows(8, 8).is_empty());

		buf.push(row("x"));
		buf.push(row("y"));
		assert_eq!(buf.split_front(1), vec![row("x")]);
		assert_eq!(buf.tail_rows(8, 8), vec![row("y")]);
	}

	#[test]
	fn tail_rows_clip_width_unicode_safely() {
		let mut buf = TranscriptBuffer::new();
		buf.push(row("café 会话"));
		let tail = buf.tail_rows(5, 1);
		assert_eq!(tail.len(), 1);
		assert_eq!(tail[0].len(), 5);
	}
}
