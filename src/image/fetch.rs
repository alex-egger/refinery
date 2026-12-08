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
pub(crate) struct Pinned<'a> {
	pub url: &'a str,
	pub bytes: u64,
	pub sha256: &'a str,
}

/// Put `pinned` at `dest`, downloading it unless it is there already. What came down of an
/// interrupted download is picked up where it stopped.
pub(crate) async fn to_file(pinned: &Pinned<'_>, dest: &Path) -> Result<(), String> {
	to_file_telling(pinned, dest, |_, _| {}).await
}

/// The same, saying how far it has got: `told` gets the bytes there are so far and the bytes
/// there will be, as a file is picked up again, about every megabyte, and at the end.
pub(crate) async fn to_file_telling(
	pinned: &Pinned<'_>,
	dest: &Path,
	told: impl FnMut(u64, u64) + Send,
) -> Result<(), String> {
	crate::install_tls_provider();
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
pub(crate) fn whole(path: &Path, bytes: u64) -> bool {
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
mod tests {
	use super::*;

	use std::{
		io::{Read, Write},
		sync::{
			Arc,
			atomic::{AtomicU64, AtomicUsize, Ordering},
		},
	};

	static SCRATCHES: AtomicU64 = AtomicU64::new(0);

	/// A server on this machine that answers `GET /file` with `body`: in a range when one is
	/// asked for, and whole otherwise. It counts the requests it gets.
	fn serve(body: Arc<Vec<u8>>) -> (String, Arc<AtomicUsize>) {
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let url = format!("http://{}/file", listener.local_addr().unwrap());
		let asks = Arc::new(AtomicUsize::new(0));
		let counted = asks.clone();
		std::thread::spawn(move || {
			for stream in listener.incoming().take(8) {
				let mut stream = stream.unwrap();
				let mut request = [0; 1024];
				let read = stream.read(&mut request).unwrap_or(0);
				let text = String::from_utf8_lossy(&request[..read]).into_owned();
				counted.fetch_add(1, Ordering::SeqCst);
				let range = text.lines().find_map(|line| {
					let value = line.strip_prefix("range: bytes=")?;
					let from: usize = value.trim_end_matches('-').parse().ok()?;
					Some(from)
				});
				let (status, slice): (&str, &[u8]) = match range {
					Some(from) if from == body.len() => ("416 Range Not Satisfiable", &[]),
					Some(from) => ("206 Partial Content", &body[from..]),
					None => ("200 OK", &body[..]),
				};
				write!(
					stream,
					"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
					slice.len()
				)
				.unwrap();
				stream.write_all(slice).unwrap();
			}
		});
		(url, asks)
	}

	fn sha256(body: &[u8]) -> String {
		hex(ring::digest::digest(&SHA256, body).as_ref())
	}

	/// `body` fetched from `url` as a file pinned to what it hashes to.
	async fn fetch_pinned(
		client: &reqwest::Client,
		url: &str,
		body: &[u8],
		dest: &Path,
	) -> Result<(), String> {
		fetch(
			client,
			&Pinned {
				url,
				bytes: body.len() as u64,
				sha256: &sha256(body),
			},
			dest,
			|_, _| {},
		)
		.await
	}

	/// A client for this machine alone: a proxy in the environment is not for it.
	fn local() -> reqwest::Client {
		crate::install_tls_provider();
		reqwest::Client::builder().no_proxy().build().unwrap()
	}

	/// A scratch directory of this test's own, removed when it is done with.
	struct Scratch(PathBuf);

	impl Scratch {
		fn new() -> Self {
			let dir = std::env::temp_dir().join(format!(
				"refinery-fetch-{}-{}",
				std::process::id(),
				SCRATCHES.fetch_add(1, Ordering::Relaxed)
			));
			let _ = std::fs::remove_dir_all(&dir);
			std::fs::create_dir_all(&dir).unwrap();
			Self(dir)
		}
	}

	impl Drop for Scratch {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	#[tokio::test]
	async fn a_file_is_fetched_once_resumed_and_kept_only_when_it_matches() {
		let body: Vec<u8> = (0..300_000u32).map(|n| n as u8).collect();
		let (url, asks) = serve(Arc::new(body.clone()));
		let client = local();
		let scratch = Scratch::new();

		let dest = scratch.0.join("unet").join("model.safetensors");
		fetch_pinned(&client, &url, &body, &dest).await.unwrap();
		assert_eq!(std::fs::read(&dest).unwrap(), body);
		assert_eq!(asks.load(Ordering::SeqCst), 1);
		// There, it is not asked for again.
		fetch_pinned(&client, &url, &body, &dest).await.unwrap();
		assert_eq!(asks.load(Ordering::SeqCst), 1, "the file is there");

		// Half of it came down in an earlier session: the rest is asked for by range.
		let dest = scratch.0.join("vae").join("model.safetensors");
		let part = part_of(&dest);
		std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
		std::fs::write(&part, &body[..100_000]).unwrap();
		fetch_pinned(&client, &url, &body, &dest).await.unwrap();
		assert_eq!(std::fs::read(&dest).unwrap(), body);
		assert!(!part.exists(), "the finished download is the file now");
		let asked = asks.load(Ordering::SeqCst);
		assert_eq!(asked, 2);

		// A part file as long as the file needs no bytes, only the sum.
		std::fs::remove_file(&dest).unwrap();
		std::fs::write(&part, &body).unwrap();
		fetch_pinned(&client, &url, &body, &dest).await.unwrap();
		assert_eq!(asks.load(Ordering::SeqCst), asked + 1);
		assert!(!part.exists());

		// A part file longer than the file is not this file: it starts over.
		std::fs::write(&part, [body.as_slice(), b"extra"].concat()).unwrap();
		std::fs::remove_file(&dest).unwrap();
		fetch_pinned(&client, &url, &body, &dest).await.unwrap();
		assert_eq!(std::fs::read(&dest).unwrap(), body);
		assert_eq!(asks.load(Ordering::SeqCst), asked + 2);
	}

	#[tokio::test]
	async fn a_download_says_how_far_it_has_got() {
		let body: Vec<u8> = (0..2_500_000u32).map(|n| n as u8).collect();
		let whole = body.len() as u64;
		let (url, _) = serve(Arc::new(body.clone()));
		let scratch = Scratch::new();
		let dest = scratch.0.join("told.bin");
		let mut heard = Vec::new();
		fetch(
			&local(),
			&Pinned {
				url: &url,
				bytes: whole,
				sha256: &sha256(&body),
			},
			&dest,
			|done, total| heard.push((done, total)),
		)
		.await
		.unwrap();
		assert_eq!(std::fs::read(&dest).unwrap(), body);
		// About every megabyte, never past the end, and whole at the end. How many words a
		// download gives depends on the chunks its body arrives in: Windows hands this one two
		// where Linux and macOS hand it three, and both satisfy the rule.
		assert_eq!(heard.last().copied(), Some((whole, whole)));
		assert!(
			heard
				.iter()
				.all(|(done, total)| done <= total && *total == whole)
		);
		assert!(heard.len() >= 2, "{heard:?}");
		for pair in heard.windows(2) {
			let (before, after) = (pair[0].0, pair[1].0);
			assert!(
				after >= before && (after == whole || after - before >= TELL_EVERY),
				"{heard:?}"
			);
		}
	}

	#[tokio::test]
	async fn what_does_not_match_the_checksum_is_not_kept() {
		let body = b"not what the release says".to_vec();
		let (url, _) = serve(Arc::new(body.clone()));
		let scratch = Scratch::new();
		let dest = scratch.0.join("engine.zip");
		let other = sha256(b"what the release says");
		let error = fetch(
			&local(),
			&Pinned {
				url: &url,
				bytes: body.len() as u64,
				sha256: &other,
			},
			&dest,
			|_, _| {},
		)
		.await
		.err()
		.unwrap_or_default();
		assert!(error.contains("did not match the checksum"), "{error}");
		assert!(!dest.exists());
		assert!(!part_of(&dest).exists(), "nothing of it is kept to resume");
	}

	#[tokio::test]
	async fn a_server_that_cannot_be_reached_says_so() {
		// Port 0: no socket can listen on it. A port bound for its number and let go would be
		// lent, and in a parallel run another test's server can have taken it by the time this
		// one connects.
		let url = "http://127.0.0.1:0/file";
		let scratch = Scratch::new();
		let error = fetch(
			&local(),
			&Pinned {
				url,
				bytes: 10,
				sha256: "0000",
			},
			&scratch.0.join("x.bin"),
			|_, _| {},
		)
		.await
		.err()
		.unwrap_or_default();
		assert!(error.contains("could not download"), "{error}");
		assert!(error.contains("the next try goes on from there"), "{error}");
	}

	#[tokio::test]
	async fn a_body_that_ends_early_is_kept_to_go_on_from() {
		let body: Vec<u8> = (0..100_000u32).map(|n| n as u8).collect();
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let url = format!("http://{}/file", listener.local_addr().unwrap());
		let shorter = body[..40_000].to_vec();
		std::thread::spawn(move || {
			for stream in listener.incoming().take(1) {
				let mut stream = stream.unwrap();
				let mut request = [0; 1024];
				let _ = stream.read(&mut request);
				// No length, and the connection closes early: what was sent is what there is.
				write!(stream, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").unwrap();
				let _ = stream.write_all(&shorter);
			}
		});
		let scratch = Scratch::new();
		let dest = scratch.0.join("short.bin");
		let error = fetch_pinned(&local(), &url, &body, &dest)
			.await
			.err()
			.unwrap_or_default();
		assert!(
			error.contains("came down short: 40000 of 100000 bytes"),
			"{error}"
		);
		assert!(!dest.exists());
		assert_eq!(
			std::fs::metadata(part_of(&dest)).unwrap().len(),
			40_000,
			"what came down is kept"
		);
	}

	#[test]
	fn a_part_file_is_named_for_this_process_and_ends_in_part() {
		let dest = Path::new("/cache/unet/diffusion_pytorch_model.safetensors");
		assert_eq!(
			part_of(dest).file_name().unwrap().to_str().unwrap(),
			format!(
				"diffusion_pytorch_model.safetensors.{}.part",
				std::process::id()
			)
		);
		assert!(STALE > Duration::from_secs(3600));
	}
}
