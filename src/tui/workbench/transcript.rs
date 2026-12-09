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
mod tests;
