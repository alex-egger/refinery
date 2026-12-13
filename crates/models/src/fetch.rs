//! Fetching a file that is pinned: resumed where it stopped, and kept only once it matches the
//! checksum its release reports.

use std::{
	path::{Path, PathBuf},
	time::Duration,
};

use futures::StreamExt;
use ring::digest::{Context, SHA256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, SeekFrom};

/// How long to wait for the next bytes of a download before trying the request again.
const STALL: Duration = Duration::from_secs(60);
/// How many requests one file gets: the first, and more if one stops short.
const MOST_TRIES: usize = 4;
/// A block of a file is read back and written out this much at a time.
const BLOCK: usize = 1024 * 1024;
/// A part file nothing has written to for this long belongs to a session that is gone.
const STALE: Duration = Duration::from_secs(24 * 60 * 60);
/// How many bytes come down between one word of how far a download has got and the next.
const TELL_EVERY: u64 = 1024 * 1024;

/// A file as its release publishes it: where from, how long, and what it must hash to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pinned<'a> {
	pub url: &'a str,
	pub bytes: u64,
	pub sha256: &'a str,
}

/// Put `pinned` at `dest`, downloading it unless it is there already. What came down of an
/// interrupted download is picked up where it stopped.
pub fn to_file<'a>(
	pinned: &'a Pinned<'a>,
	dest: &'a Path,
) -> refinery_base::BoxedFuture<'a, Result<(), String>> {
	std::boxed::Box::pin(to_file_chain(pinned, dest))
}

async fn to_file_chain(pinned: &Pinned<'_>, dest: &Path) -> Result<(), String> {
	to_file_telling(pinned, dest, |_, _| {}).await
}

/// The same, saying how far it has got: `told` gets the bytes there are so far and the bytes
/// there will be, as a file is picked up again, about every megabyte, and at the end.
pub(crate) async fn to_file_telling(
	pinned: &Pinned<'_>,
	dest: &Path,
	told: impl FnMut(u64, u64) + Send,
) -> Result<(), String> {
	refinery_base::install_tls_provider();
	let client = reqwest::Client::builder()
		.connect_timeout(Duration::from_secs(30))
		.build()
		.map_err(|e| format!("HTTP client setup failed: {e}"))?;
	fetch(&client, pinned, dest, told).await
}

async fn fetch(
	client: &reqwest::Client,
	pinned: &Pinned<'_>,
	dest: &Path,
	mut told: impl FnMut(u64, u64) + Send,
) -> Result<(), String> {
	if whole(dest, pinned.bytes) {
		return Ok(());
	}
	let Some(parent) = dest.parent() else {
		return Err(format!("{} has no directory to land in", dest.display()));
	};
	std::fs::create_dir_all(parent)
		.map_err(|e| format!("could not create {}: {e}", parent.display()))?;
	let part = part_of(dest);
	let mut last = String::new();
	let mut digest = None;
	for attempt in 1..=MOST_TRIES {
		match pull(client, pinned, &part, &mut told).await {
			Ok(context) => {
				digest = Some(context);
				break;
			}
			Err(error) => {
				last = error;
				if attempt < MOST_TRIES {
					tokio::time::sleep(Duration::from_secs(1)).await;
				}
			}
		}
	}
	let Some(digest) = digest else {
		return Err(format!(
			"could not download {}: {last}. What came down is kept, and the next try goes on from \
			 there",
			pinned.url
		));
	};
	// Kept when short: the next try goes on from there.
	if !whole(&part, pinned.bytes) {
		return Err(format!(
			"{} came down short: {} of {} bytes. What came down is kept, and the next try goes on \
			 from there",
			pinned.url,
			std::fs::metadata(&part).map_or(0, |meta| meta.len()),
			pinned.bytes
		));
	}
	if hex(digest.finish().as_ref()) != pinned.sha256 {
		let _ = std::fs::remove_file(&part);
		return Err(format!(
			"{} did not match the checksum its release reports, so it was not kept",
			pinned.url
		));
	}
	match tokio::fs::rename(&part, dest).await {
		Ok(()) => {}
		// Another session finished the same file first: theirs is the same bytes.
		Err(_) if whole(dest, pinned.bytes) => {
			let _ = tokio::fs::remove_file(&part).await;
		}
		Err(e) => {
			return Err(format!(
				"could not move the download to {}: {e}",
				dest.display()
			));
		}
	}
	sweep_stale_parts(parent).await;
	Ok(())
}

/// Whether `path` is a file of exactly `bytes`.
pub fn whole(path: &Path, bytes: u64) -> bool {
	std::fs::metadata(path).is_ok_and(|meta| meta.len() == bytes)
}

/// Where a download is written until it is whole: named for this process, so two sessions
/// downloading at once never write to one file.
fn part_of(dest: &Path) -> PathBuf {
	let mut name = dest.file_name().unwrap_or_default().to_os_string();
	name.push(format!(".{}.part", std::process::id()));
	dest.with_file_name(name)
}

/// One request, from where the part file stops to the end of the file. The sum it returns covers
/// every byte in the part file when the request ends.
async fn pull(
	client: &reqwest::Client,
	pinned: &Pinned<'_>,
	part: &Path,
	told: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<Context, String> {
	let mut request = client.get(pinned.url);
	let mut file = tokio::fs::OpenOptions::new()
		.read(true)
		.write(true)
		.create(true)
		.truncate(false)
		.open(part)
		.await
		.map_err(|e| format!("could not write {}: {e}", part.display()))?;
	let mut have = file.metadata().await.map_err(|e| e.to_string())?.len();
	// Longer than the whole file is not this file: it starts over.
	if have > pinned.bytes {
		file.set_len(0).await.map_err(|e| e.to_string())?;
		have = 0;
	}
	let mut context = Context::new(&SHA256);
	let mut last_told = have;
	if have > 0 {
		file.seek(SeekFrom::Start(0))
			.await
			.map_err(|e| e.to_string())?;
		context = sum_of(&mut file, have, context).await?;
		request = request.header(reqwest::header::RANGE, format!("bytes={have}-"));
		told(have, pinned.bytes);
	}
	let response = tokio::time::timeout(STALL, request.send())
		.await
		.map_err(|_| "no answer in 60 seconds".to_string())?
		.map_err(|e| format!("could not download {}: {e}", pinned.url))?;
	// Nothing left to ask for: the part file is already as long as the file.
	if response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
		told(pinned.bytes, pinned.bytes);
		return Ok(context);
	}
	let response = response
		.error_for_status()
		.map_err(|e| format!("could not download {}: {e}", pinned.url))?;
	// A server that answers a range with the whole file gives it all: the sum starts again.
	let restarted = have > 0 && response.status() != reqwest::StatusCode::PARTIAL_CONTENT;
	if restarted {
		file.set_len(0).await.map_err(|e| e.to_string())?;
		context = Context::new(&SHA256);
	}
	file.seek(SeekFrom::End(0))
		.await
		.map_err(|e| e.to_string())?;
	let mut stream = response.bytes_stream();
	// How many bytes are down: what the part file held, unless the file started over.
	let mut done = if restarted { 0 } else { have };
	loop {
		let chunk = tokio::time::timeout(STALL, stream.next())
			.await
			.map_err(|_| "the download stopped sending for 60 seconds".to_string())?;
		let Some(chunk) = chunk else {
			break;
		};
		let chunk = chunk.map_err(|e| format!("could not download {}: {e}", pinned.url))?;
		file.write_all(&chunk)
			.await
			.map_err(|e| format!("could not write {}: {e}", part.display()))?;
		context.update(&chunk);
		done += chunk.len() as u64;
		if done - last_told >= TELL_EVERY {
			told(done, pinned.bytes);
			last_told = done;
		}
	}
	file.flush().await.map_err(|e| e.to_string())?;
	file.sync_all().await.map_err(|e| e.to_string())?;
	told(done, pinned.bytes);
	Ok(context)
}

/// The sum of the first `have` bytes of a file, to carry on from.
async fn sum_of(
	file: &mut tokio::fs::File,
	have: u64,
	mut context: Context,
) -> Result<Context, String> {
	let mut left = have;
	let mut block = vec![0; BLOCK];
	while left > 0 {
		let want = left.min(BLOCK as u64) as usize;
		file.read_exact(&mut block[..want])
			.await
			.map_err(|e| e.to_string())?;
		context.update(&block[..want]);
		left -= want as u64;
	}
	Ok(context)
}

/// Part files a day old or more: a session that was interrupted left them, and nothing resumes
/// them now.
async fn sweep_stale_parts(dir: &Path) {
	let Ok(mut entries) = tokio::fs::read_dir(dir).await else {
		return;
	};
	while let Ok(Some(entry)) = entries.next_entry().await {
		let path = entry.path();
		let ours = path.extension().is_some_and(|ext| ext == "part");
		let stale = entry
			.metadata()
			.await
			.ok()
			.and_then(|meta| meta.modified().ok())
			.is_some_and(|modified| modified.elapsed().is_ok_and(|age| age > STALE));
		if ours && stale {
			let _ = tokio::fs::remove_file(&path).await;
		}
	}
}

fn hex(bytes: &[u8]) -> String {
	bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests;
