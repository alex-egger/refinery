//! SD-Turbo on this machine, through stable-diffusion.cpp: a small image model that draws in
//! one step on a CPU.
//!
//! The engine (some tens of megabytes) and the model (2.6 GB) are fetched from their releases the
//! first time an image is drawn, each checked against the checksum its release reports, and kept
//! under `~/.cache/refinery/image`. The model's files are pinned in [`crate::loop_v1::models`],
//! where `/models` can put them here before the first image.

use std::{
	path::{Path, PathBuf},
	process::{Output, Stdio},
	sync::atomic::{AtomicU64, Ordering},
	time::Duration,
};

use tokio::process::Command;

use super::{fetch, note, zip};
use crate::loop_v1::models;

/// What the model is called in its release notes, and on screen.
pub(crate) const MODEL: &str = "sd-turbo";

/// The stable-diffusion.cpp release the engine comes from, with the length and checksum GitHub
/// reports for each archive. Linux on x86_64, macOS on Apple silicon and Windows on x86_64 have
/// builds; an Intel Mac and Linux on Arm do not.
///
/// Not the newest release: since October 2026 its Linux build is made on Ubuntu 26.04, and the
/// binaries that come out of it need a glibc of 2.43 to start. This one asks for 2.38, which
/// every distribution of the last few years has, and draws as well.
const ENGINE: Option<(&str, u64, &str)> =
	if cfg!(all(target_arch = "x86_64", target_os = "linux")) {
		Some((
			"sd-master-2a4ebba-bin-Linux-Ubuntu-24.04-x86_64.zip",
			25_469_047,
			"d9269a4c3f563735e840d9effc2d3afb7523a4c5d72b7bba66dc0b5950930833",
		))
	} else if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
		Some((
			"sd-master-2a4ebba-bin-Darwin-macOS-26.6.2-arm64.zip",
			34_375_179,
			"bae591e82af0145ba6859bb36ff989b18174186f2cc5a61916756abd9b4b982d",
		))
	} else if cfg!(all(target_arch = "x86_64", target_os = "windows")) {
		Some((
			"sd-master-2a4ebba-bin-win-cpu-x64.zip",
			17_213_775,
			"71cfaad8b4dc98f0988585faa82a29c6c831c9c8ba236d053a44edfbdd64f293",
		))
	} else {
		None
	};

const RELEASE: &str =
	"https://github.com/leejet/stable-diffusion.cpp/releases/download/master-906-2a4ebba";
const BINARY: &str = if cfg!(windows) {
	"sd-cli.exe"
} else {
	"sd-cli"
};

/// The directory under the cache that holds this platform's engine.
const PLATFORM: &str = if cfg!(all(target_arch = "x86_64", target_os = "linux")) {
	"x86_64-linux"
} else if cfg!(all(target_arch = "aarch64", target_os = "macos")) {
	"aarch64-macos"
} else if cfg!(all(target_arch = "x86_64", target_os = "windows")) {
	"x86_64-windows"
} else {
	"unknown"
};

/// Whether an engine can be had for this platform at all.
pub(crate) const SUPPORTED: bool = ENGINE.is_some();

/// Past this, more threads made a draw slower rather than faster.
const MAX_THREADS: usize = 16;
/// How long one draw gets. The first reads 2.6 GB of weights off the disk.
const DRAW_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// The engine takes a caption, not a paragraph.
const PROMPT_CHARS: usize = 300;

/// Draws so far in this process: each writes its image to a file of its own.
static DRAWS: AtomicU64 = AtomicU64::new(0);
/// One install at a time, so two images asked for together do not both fetch the model.
static INSTALLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn cache_dir() -> Option<PathBuf> {
	crate::loop_v1::local::cache_dir().map(|cache| cache.join("image"))
}

fn engine_dir() -> Option<PathBuf> {
	cache_dir().map(|dir| dir.join("engine").join(PLATFORM))
}

fn model_dir() -> Option<PathBuf> {
	models::dir(models::by(models::Kind::Draw))
}

fn no_home() -> String {
	"no home directory: the image engine and the model live in ~/.cache/refinery".to_string()
}

/// How many bytes are left to fetch before the first image: nothing, once the engine and the
/// model are in place.
pub(crate) fn outstanding() -> u64 {
	let engine = match (ENGINE, engine_dir()) {
		(Some((_, bytes, _)), Some(dir)) if !dir.join(BINARY).is_file() => bytes,
		_ => 0,
	};
	let draw = models::by(models::Kind::Draw);
	let weights =
		model_dir().map_or_else(|| draw.bytes(), |dir| models::outstanding_in(&dir, draw));
	engine + weights
}

/// The engine and the model, in place: fetched from their releases if they are not there yet.
/// What is being fetched is said on screen as it starts.
pub(crate) async fn ensure() -> Result<PathBuf, String> {
	let _turn = INSTALLING.lock().await;
	let engine_dir = engine_dir().ok_or_else(no_home)?;
	let engine = engine_dir.join(BINARY);
	if !engine.is_file() {
		let Some((file, bytes, checksum)) = ENGINE else {
			return Err(format!(
				"stable-diffusion.cpp has no build for this platform. Put an `{BINARY}` of your own, \
				 with its libraries, at {}, or draw in the cloud",
				engine_dir.display()
			));
		};
		note(format!(
			"fetching the image engine ({} MB, once)",
			bytes / 1_000_000
		));
		let archive = engine_dir.join(file);
		fetch::to_file(
			&fetch::Pinned {
				url: &format!("{RELEASE}/{file}"),
				bytes,
				sha256: checksum,
			},
			&archive,
		)
		.await?;
		let unpacked = unpack(&archive, &engine_dir);
		let _ = std::fs::remove_file(&archive);
		unpacked?;
		if !engine.is_file() {
			return Err(format!(
				"the engine's release held no `{BINARY}` for this platform; nothing was installed at {}",
				engine.display()
			));
		}
	}
	let model_dir = model_dir().ok_or_else(no_home)?;
	for file in models::by(models::Kind::Draw).files {
		let dest = model_dir.join(file.at);
		if fetch::whole(&dest, file.bytes) {
			continue;
		}
		note(format!(
			"fetching {MODEL}: {} ({} MB, once)",
			file.at,
			file.bytes / 1_000_000
		));
		fetch::to_file(
			&fetch::Pinned {
				url: file.url,
				bytes: file.bytes,
				sha256: file.sha256,
			},
			&dest,
		)
		.await?;
	}
	Ok(model_dir)
}

/// Write the files of the engine's archive next to each other in `dir`.
fn unpack(archive: &Path, dir: &Path) -> Result<(), String> {
	let mut archive = std::fs::File::open(archive)
		.map_err(|e| format!("could not read {}: {e}", archive.display()))?;
	for entry in zip::directory(&mut archive)? {
		zip::unpack(&mut archive, &entry, &dir.join(&entry.name))?;
	}
	Ok(())
}

/// Draw `prompt` at `width` by `height`, and give the PNG. A new seed every time, so the same
/// prompt never gives the same image twice.
pub(crate) async fn draw(prompt: &str, width: u32, height: u32) -> Result<Vec<u8>, String> {
	let model = ensure().await?;
	let engine_dir = engine_dir().ok_or_else(no_home)?;
	note(format!(
		"drawing with {MODEL} on this machine: {width}×{height}"
	));
	let out = std::env::temp_dir().join(format!(
		"refinery-image-{}-{}.png",
		std::process::id(),
		DRAWS.fetch_add(1, Ordering::Relaxed)
	));
	let threads = std::thread::available_parallelism()
		.map(|n| n.get())
		.unwrap_or(1)
		.min(MAX_THREADS)
		.to_string();
	let draw = Command::new(engine_dir.join(BINARY))
		.arg("-m")
		.arg(&model)
		.arg("-p")
		.arg(caption(prompt))
		.arg("-o")
		.arg(&out)
		.arg("-W")
		.arg(width.to_string())
		.arg("-H")
		.arg(height.to_string())
		// One step with no guidance is what SD-Turbo is made for. A scale of 0 would ignore the
		// prompt altogether, and 7, the usual one, over-saturates it.
		.args([
			"-s",
			"-1",
			"--cfg-scale",
			"1.0",
			"--steps",
			"1",
			"-t",
			&threads,
		])
		// Its libraries sit beside it and are found from there, wherever it is called from.
		.current_dir(&engine_dir)
		.stdin(Stdio::null())
		.kill_on_drop(true)
		.output();
	let output = match tokio::time::timeout(DRAW_TIMEOUT, draw).await {
		Ok(Ok(output)) => output,
		Ok(Err(error)) => return Err(format!("the image engine would not start: {error}")),
		Err(_) => return Err("the engine did not draw an image in ten minutes".to_string()),
	};
	if !output.status.success() {
		return Err(failure(&output, &engine_dir));
	}
	let png = std::fs::read(&out).unwrap_or_default();
	let _ = std::fs::remove_file(&out);
	if !png.starts_with(b"\x89PNG") {
		return Err("the engine wrote no image".to_string());
	}
	Ok(png)
}

/// Why a draw that did not finish did not, in a line: what the engine said last, or, for a
/// binary that will not start on this system, what it needs.
fn failure(output: &Output, engine_dir: &Path) -> String {
	let said = String::from_utf8_lossy(&output.stderr);
	if wont_start(&said) {
		return format!(
			"the engine's binary will not run on this system: it needs a newer glibc, or a system \
			 library that is not here. Build stable-diffusion.cpp from its source and put \
			 `sd-cli` beside its libraries in {}, or draw in the cloud",
			engine_dir.display()
		);
	}
	let stdout = String::from_utf8_lossy(&output.stdout);
	let last = said
		.lines()
		.chain(stdout.lines())
		.rev()
		.map(str::trim)
		.find(|line| !line.is_empty())
		.unwrap_or("");
	let cut: String = last.chars().take(240).collect();
	format!("the image engine stopped with {}: {cut}", output.status)
}

/// Whether what the engine said is a loader refusing the binary, rather than a draw that went
/// wrong.
fn wont_start(said: &str) -> bool {
	["GLIBC_", "cannot open shared object", "libstdc++.so"]
		.iter()
		.any(|known| said.contains(known))
}

/// The prompt as the engine takes it: its first line, cut to a caption at the end of a word.
fn caption(prompt: &str) -> String {
	let line = prompt
		.lines()
		.map(str::trim)
		.find(|line| !line.is_empty())
		.unwrap_or("");
	if line.chars().count() <= PROMPT_CHARS {
		return line.to_string();
	}
	let cut: String = line.chars().take(PROMPT_CHARS).collect();
	match cut.rfind(' ') {
		Some(at) if at > PROMPT_CHARS / 2 => cut[..at].to_string(),
		_ => cut,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_engine_and_the_model_have_their_places_under_the_cache() {
		let cache = crate::loop_v1::local::cache_dir().unwrap();
		assert_eq!(
			engine_dir().unwrap(),
			cache.join("image").join("engine").join(PLATFORM)
		);
		assert_eq!(
			model_dir().unwrap(),
			cache.join("image").join("models").join(MODEL)
		);
		// The model is the catalog's drawing model, as it is published: 2.6 GB in three files.
		let draw = models::by(models::Kind::Draw);
		assert_eq!(MODEL, draw.id);
		assert_eq!(draw.files.len(), 3);
		assert_eq!(draw.bytes(), 2_580_060_470);
		assert!(
			draw.files
				.iter()
				.all(|file| file.at.ends_with(".safetensors"))
		);
		if let Some((file, bytes, checksum)) = ENGINE {
			assert_eq!(checksum.len(), 64);
			assert!(bytes > 1_000_000);
			assert!(file.ends_with(".zip"));
		}
		assert!(RELEASE.ends_with("master-906-2a4ebba"));
	}

	#[test]
	fn a_prompt_goes_to_the_engine_as_a_caption() {
		assert_eq!(
			caption("  a red fox in the snow  "),
			"a red fox in the snow"
		);
		assert_eq!(caption("first line\nsecond line"), "first line");
		assert_eq!(caption(""), "");
		let cut = caption(&"word ".repeat(100));
		assert!(cut.chars().count() <= 300, "{}", cut.chars().count());
		assert!(cut.ends_with("word"), "{cut}");
		// One long word is cut where the limit is.
		assert_eq!(caption(&"x".repeat(400)).chars().count(), 300);
	}

	#[test]
	fn a_loader_refusing_the_binary_is_told_apart_from_a_draw_gone_wrong() {
		assert!(wont_start(
			"/lib/x86_64-linux-gnu/libc.so.6: version `GLIBC_2.43' not found"
		));
		assert!(wont_start(
			"error while loading shared libraries: libzstd.so.1: cannot open shared object file"
		));
		assert!(!wont_start("sampling failed: shape mismatch"));
		assert!(!wont_start(""));
	}
}
