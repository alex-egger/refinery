//! The length of a value as JSON sees it, counted without building the string.

use std::io::{self, Write};

/// A `Write` sink that only counts bytes, avoiding a serialized `String` allocation.
struct ByteCountWriter(usize);

impl Write for ByteCountWriter {
	fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
		self.0 += buf.len();
		Ok(buf.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

/// Byte length of `value` as serialized by `serde_json`, without allocating a `String`.
pub fn json_serialized_len<T: serde::Serialize + ?Sized>(value: &T) -> usize {
	let mut counter = ByteCountWriter(0);
	match serde_json::to_writer(&mut counter, value) {
		Ok(()) => counter.0,
		Err(_) => 0,
	}
}

#[cfg(test)]
mod tests;
