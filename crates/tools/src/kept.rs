//! A published file as it was last published, kept for a day under the cache directory.
//!
//! A download is written under the cache only once it has been read whole, so a copy there is
//! always a whole file. A copy older than a day still answers when today's download fails, and
//! the tool that asked says so. What a file holds is parsed once for this process.

use std::{
	collections::HashMap,
	path::{Path, PathBuf},
	sync::{Arc, LazyLock, Mutex},
	time::Duration,
};

use rig::tool::ToolExecutionError;

use super::http;

/// How long a copy is used before it is downloaded again.
const FRESH_FOR: Duration = Duration::from_secs(86_400);

/// What reading one file may cost.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
	/// How long a download may take.
	pub patience: Duration,
	/// The most that is read, in bytes.
	pub max: usize,
	/// The `Accept` header sent with the ask.
	pub accept: &'static str,
}

/// What a file held, with the moment its copy was written.
type Held<T> = (u64, Arc<T>);

/// A file's contents, by the path it is kept at and the moment that file was written, so that
/// each file is parsed once for this process.
pub struct Kept<T> {
	parsed: LazyLock<Mutex<HashMap<PathBuf, Held<T>>>>,
}

impl<T> Kept<T> {
	pub const fn new() -> Self {
		Self {
			parsed: LazyLock::new(|| Mutex::new(HashMap::new())),
		}
	}
}

impl<T> Default for Kept<T> {
	fn default() -> Self {
		Self::new()
	}
}

/// `~/.cache/refinery/<folder>`: where a tool keeps what it read for a day.
pub fn cache_dir(folder: &str) -> PathBuf {
	refinery_base::cache_dir()
		.unwrap_or_else(|| std::env::temp_dir().join("refinery"))
		.join(folder)
}

/// What a kept file holds at `path`: the moment it was written, mixed with its length.
fn stamp_of(path: &Path) -> u64 {
	std::fs::metadata(path)
		.ok()
		.and_then(|meta| {
			let secs = meta
				.modified()
				.ok()?
				.duration_since(std::time::UNIX_EPOCH)
				.ok()?
				.as_secs();
			Some(secs ^ (meta.len() << 20))
		})
		.unwrap_or(0)
}

/// The file's bytes: the copy under the cache while it is a day old at most, else a fresh
/// download. The second says when the copy is older than a day, because today's download
/// failed; the third, that the bytes are a copy's and not a download's.
async fn download(
	url: &str,
	path: &Path,
	spec: Spec,
) -> Result<(Arc<Vec<u8>>, bool, bool), ToolExecutionError> {
	let age = std::fs::metadata(path)
		.ok()
		.and_then(|meta| meta.modified().ok())
		.and_then(|written| written.elapsed().ok());
	if age.is_some_and(|age| age < FRESH_FOR)
		&& let Ok(bytes) = std::fs::read(path)
	{
		return Ok((Arc::new(bytes), false, true));
	}
	let client = http::builder()?
		.timeout(spec.patience)
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	let answer = http::read(http::send(client.get(url), spec.accept).await?, spec.max).await?;
	if !answer.ok() || answer.truncated {
		// An older copy still answers, and the answer says how old it is.
		if let Ok(bytes) = std::fs::read(path) {
			return Ok((Arc::new(bytes), true, true));
		}
		return Err(if answer.truncated {
			ToolExecutionError::other(format!(
				"the file at {url} was longer than the {} MiB this tool reads",
				spec.max / (1024 * 1024)
			))
		} else {
			http::refused(&answer)
		});
	}
	Ok((Arc::new(answer.body), false, false))
}

impl<T: Send + Sync + 'static> Kept<T> {
	/// The file at `url` as it was last published, kept for a day at `path` and read by `parse`.
	/// The second says when the copy is older than a day, because today's download failed.
	pub async fn get(
		&self,
		url: &str,
		path: &Path,
		spec: Spec,
		parse: fn(&str) -> Result<T, String>,
	) -> Result<(Arc<T>, bool), ToolExecutionError> {
		let (bytes, stale, copy) = download(url, path, spec).await?;
		if copy {
			let read = self
				.parsed
				.lock()
				.unwrap_or_else(|error| error.into_inner())
				.get(path)
				.filter(|(written, _)| *written == stamp_of(path))
				.map(|(_, held)| Arc::clone(held));
			if let Some(held) = read {
				return Ok((held, stale));
			}
		}
		let text = std::str::from_utf8(&bytes).map_err(|_| {
			ToolExecutionError::other("the file is not text as it was published")
		})?;
		let held = Arc::new(parse(text).map_err(ToolExecutionError::other)?);
		if !copy {
			// Written whole before it replaces the old copy: a half file is kept nowhere.
			if let Some(dir) = path.parent()
				&& std::fs::create_dir_all(dir).is_ok()
			{
				let part = path.with_extension("part");
				if std::fs::write(&part, bytes.as_slice()).is_ok() {
					let _ = std::fs::rename(&part, path);
				}
			}
		}
		self.parsed
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.insert(path.to_path_buf(), (stamp_of(path), Arc::clone(&held)));
		Ok((held, stale))
	}
}

#[cfg(test)]
pub(crate) mod scratch {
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
}
