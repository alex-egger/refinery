//! A directory of a test's own, where a kept file is written as if it had been kept days
//! ago. Removed when the test ends.
use refinery_base::paths::CanonicalizeExt;

use std::{
	path::PathBuf,
	time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
	pub(crate) fn new(tag: &str) -> Self {
		let path = std::env::temp_dir().join(format!(
			"refinery-{tag}-{}-{}",
			std::process::id(),
			SystemTime::now()
				.duration_since(UNIX_EPOCH)
				.unwrap()
				.as_nanos()
		));
		let _ = std::fs::remove_dir_all(&path);
		std::fs::create_dir_all(&path).unwrap();
		// The system's own path for it, without Windows' verbatim prefix: a workspace is compared
		// canonicalized.
		Self(path.canonicalize_plain().unwrap())
	}

	/// A file written as if it had been kept `days` ago.
	pub(crate) fn kept(&self, file: &str, text: &str, days: u64) {
		let path = self.0.join(file);
		std::fs::write(&path, text).unwrap();
		let then = SystemTime::now() - Duration::from_secs(86_400 * days);
		std::fs::File::options()
			.write(true)
			.open(&path)
			.unwrap()
			.set_modified(then)
			.unwrap();
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}
