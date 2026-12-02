//! Bounded rolling transcript storage for a single session/tab.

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

	#[cfg(test)]
	pub fn len(&self) -> usize {
		self.rows.len()
	}

	/// Append a row, dropping the oldest when the fixed cap is exceeded.
	pub fn push(&mut self, row: Vec<Cell>) {
		if self.rows.len() == transcript::CAP {
			self.rows.pop_front();
		}
		self.rows.push_back(row);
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

	/// Plain-text view of a row (used by tests and by accessibility fallbacks).
	#[cfg(test)]
	pub fn row_text(&self, idx: usize) -> String {
		self.rows
			.get(idx)
			.map(|row| row.iter().map(|c| c.symbol()).collect())
			.unwrap_or_default()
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
		assert_eq!(buf.row_text(0), "row-10");
		assert_eq!(buf.row_text(TRANSCRIPT_CAP - 1), "row-521");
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
