//! Writing to standard output from a command line.
//!
//! `println!` panics when the reader has gone away, so `refinery memory stats | head` ended in
//! a panic and an exit code of 101. Nothing is wrong with the command when that happens: the
//! reader read what it wanted and stopped. So a command's output goes out in one write, a closed
//! pipe is not a failure, and the command's own exit code — the one a caller reads — is left
//! alone.

use std::io::Write;

/// Write `text` to `out` in one piece. A reader that has gone away is not an error; any other
/// error is the caller's to report.
pub(crate) fn write(out: &mut impl Write, text: &str) -> std::io::Result<()> {
	match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
		Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
		other => other,
	}
}

/// `write` to standard output, naming any other failure on standard error.
pub(crate) fn print(text: &str) {
	if let Err(error) = write(&mut std::io::stdout().lock(), text) {
		eprintln!("refinery: could not write to standard output: {error}");
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Read;

	#[test]
	fn a_reader_that_has_gone_away_is_not_a_failure() {
		let (reader, mut writer) = std::io::pipe().expect("a pipe");
		drop(reader);
		assert!(write(&mut writer, "a report\n").is_ok());
	}

	#[test]
	fn what_is_written_is_what_is_read() {
		let (mut reader, mut writer) = std::io::pipe().expect("a pipe");
		write(&mut writer, "a report\n").expect("the write");
		drop(writer);
		let mut read = String::new();
		reader.read_to_string(&mut read).expect("the read");
		assert_eq!(read, "a report\n");
	}
}
