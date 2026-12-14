//! The rows the static console opens with: plain data, so the crate's tests run with no
//! feature, no window and no GPU.

/// How many rows the console opens with.
pub const ROW_COUNT: usize = 200;

/// The rows the console opens with: numbered filler, one line each.
pub fn initial_rows() -> Vec<String> {
	(0..ROW_COUNT)
		.map(|i| {
			format!("row {i:03} — the quick brown fox jumps over the lazy dog 0123456789")
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_console_opens_with_two_hundred_rows() {
		assert_eq!(initial_rows().len(), ROW_COUNT);
	}

	#[test]
	fn a_row_names_its_number() {
		let rows = initial_rows();
		assert!(rows[0].starts_with("row 000"));
		assert!(rows[ROW_COUNT - 1].starts_with("row 199"));
	}
}
