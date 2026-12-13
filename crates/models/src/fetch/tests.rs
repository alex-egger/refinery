use super::*;

use refinery_base::Error;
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
) -> Result<(), Error> {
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
	refinery_base::install_tls_provider();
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
	.map(|error| error.to_string())
	.unwrap_or_default();
	assert!(
		error.to_string().contains("did not match the checksum"),
		"{error}"
	);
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
	.map(|error| error.to_string())
	.unwrap_or_default();
	assert!(error.to_string().contains("could not download"), "{error}");
	assert!(
		error
			.to_string()
			.contains("the next try goes on from there"),
		"{error}"
	);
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
		.map(|error| error.to_string())
		.unwrap_or_default();
	assert!(
		error
			.to_string()
			.contains("came down short: 40000 of 100000 bytes"),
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
