//! An image from the system clipboard, to go with the next prompt.

use std::process::Command;

use rig::message::{DocumentSourceKind, Image, ImageMediaType, UserContent};

use refinery_base::Error;
use refinery_base::base64::encode;
use refinery_base::error::Context as _;

/// The most an image from the clipboard may weigh, before it is encoded for the model.
const MAX_BYTES: usize = 12 * 1024 * 1024;

/// The kinds of image asked of the clipboard first, best known first. Only the Linux
/// clipboard is asked for kinds; the others hand over a PNG.
const PREFERRED: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/// An image read from the system clipboard.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipboardImage {
	bytes: Vec<u8>,
	media_type: ImageMediaType,
	width: Option<u32>,
	height: Option<u32>,
}

impl ClipboardImage {
	/// The image in the system clipboard, if it holds one. A program is started and waited for,
	/// so this belongs on a blocking thread.
	pub fn read() -> Result<Self, Error> {
		Self::from_bytes(platform::read()?)
	}

	/// An image from bytes, if they are one of a kind a model here reads.
	pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, Error> {
		if bytes.is_empty() {
			return Err("the clipboard image is empty".into());
		}
		if bytes.len() > MAX_BYTES {
			return Err(format!(
				"the image is {:.1} MB, more than the 12 MB a prompt can carry",
				bytes.len() as f64 / (1024.0 * 1024.0)
			)
			.into());
		}
		let media_type = ImageMediaType::sniff(&bytes).ok_or_else(|| {
			"the clipboard holds an image in a form no model here reads (png, jpeg, gif and webp \
			 go)"
				.to_string()
		})?;
		let (width, height) = size(&bytes, &media_type);
		Ok(Self {
			bytes,
			media_type,
			width,
			height,
		})
	}

	/// `1100×496 png`, or only the kind when its size could not be read.
	pub fn describe(&self) -> String {
		match (self.width, self.height) {
			(Some(width), Some(height)) => {
				format!("{width}×{height} {}", self.media_type.extension())
			}
			_ => self.media_type.extension().to_string(),
		}
	}

	/// The image as the model reads it.
	pub fn to_content(&self) -> UserContent {
		UserContent::Image(Image {
			data: DocumentSourceKind::Base64(encode(&self.bytes)),
			media_type: Some(self.media_type.clone()),
			detail: None,
			native: None,
		})
	}
}

/// Two bytes out of an image's header, as a number.
fn u16_at(bytes: &[u8], at: usize, big_endian: bool) -> Option<u16> {
	let pair: [u8; 2] = bytes.get(at..at + 2)?.try_into().ok()?;
	Some(if big_endian {
		u16::from_be_bytes(pair)
	} else {
		u16::from_le_bytes(pair)
	})
}

/// Four bytes out of an image's header, as a number.
fn u32_at(bytes: &[u8], at: usize, big_endian: bool) -> Option<u32> {
	let four: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
	Some(if big_endian {
		u32::from_be_bytes(four)
	} else {
		u32::from_le_bytes(four)
	})
}

/// The image's size, read from its header where the format keeps it.
fn size(bytes: &[u8], media_type: &ImageMediaType) -> (Option<u32>, Option<u32>) {
	match media_type {
		ImageMediaType::PNG => (u32_at(bytes, 16, true), u32_at(bytes, 20, true)),
		ImageMediaType::GIF => (
			u16_at(bytes, 6, false).map(u32::from),
			u16_at(bytes, 8, false).map(u32::from),
		),
		ImageMediaType::JPEG => jpeg_size(bytes),
		ImageMediaType::WEBP => webp_size(bytes),
		_ => (None, None),
	}
}

/// The size in a JPEG's first frame, found by walking its segments: the frame header sits
/// wherever the encoder put it.
fn jpeg_size(bytes: &[u8]) -> (Option<u32>, Option<u32>) {
	let mut at = 2;
	while at + 4 <= bytes.len() {
		// A frame header carries the size at the same place in each of its kinds.
		let frame = matches!(
			bytes[at + 1],
			0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF
		);
		if frame {
			return (
				u16_at(bytes, at + 7, true).map(u32::from),
				u16_at(bytes, at + 5, true).map(u32::from),
			);
		}
		if bytes[at] != 0xFF || at + 4 > bytes.len() {
			break;
		}
		at += 2 + usize::from(u16_at(bytes, at + 2, true).unwrap_or(0));
	}
	(None, None)
}

/// The size in a WebP's header, for each of its three layouts.
fn webp_size(bytes: &[u8]) -> (Option<u32>, Option<u32>) {
	let Some(layout) = bytes.get(12..16) else {
		return (None, None);
	};
	match layout {
		b"VP8 " => (
			u16_at(bytes, 26, false).map(|bits| u32::from(bits & 0x3FFF)),
			u16_at(bytes, 28, false).map(|bits| u32::from(bits & 0x3FFF)),
		),
		b"VP8L" => u32_at(bytes, 21, false)
			.map(|bits| (Some((bits & 0x3FFF) + 1), Some(((bits >> 14) & 0x3FFF) + 1)))
			.unwrap_or((None, None)),
		b"VP8X" => (
			bytes
				.get(24..27)
				.map(|three| u32::from_le_bytes([three[0], three[1], three[2], 0]) + 1),
			bytes
				.get(27..30)
				.map(|three| u32::from_le_bytes([three[0], three[1], three[2], 0]) + 1),
		),
		_ => (None, None),
	}
}

/// `command` given the filtered environment a child of this run inherits: a clipboard
/// program needs nothing of this run's keys, and gets only what
/// [`refinery_base::keys::child_environment`] keeps.
fn child_of_run(mut command: Command) -> Command {
	command.env_clear();
	command.envs(refinery_base::keys::child_environment());
	command
}

// Both clipboards below are compiled on every platform and the name is the platform's own, so
// the one this machine does not run is type-checked and linted here.
#[allow(dead_code)]
mod linux {
	//! Wayland's clipboard through `wl-paste`, or X11's through `xclip`.

	use super::*;

	/// What the clipboard offers, each kind on its own line.
	fn listed(program: &str, list_args: &[&str]) -> Result<String, Error> {
		let out = child_of_run(Command::new(program))
			.args(list_args)
			.output()
			.context(format!("{program} could not be started"))?;
		if !out.status.success() {
			return Err(format!(
				"{program} could not read the clipboard: {}",
				String::from_utf8_lossy(&out.stderr).trim()
			)
			.into());
		}
		Ok(String::from_utf8_lossy(&out.stdout).into_owned())
	}

	/// The kind of image to ask for: the best known one it offers, or any image at all.
	fn image_kind(types: &str) -> Result<String, Error> {
		let kinds: Vec<&str> = types.lines().map(str::trim).collect();
		PREFERRED
			.iter()
			.find(|preferred| kinds.contains(preferred))
			.or_else(|| kinds.iter().find(|kind| kind.starts_with("image/")))
			.map(|kind| (*kind).to_string())
			.ok_or_else(|| {
				format!(
					"the clipboard holds no image{}",
					kinds
						.first()
						.map(|first| format!(" (it holds {first})"))
						.unwrap_or_default()
				)
			})
			.map_err(Error::from)
	}

	/// The bytes the program gave, or why it gave none.
	fn bytes(program: &str, kind: &str, out: std::process::Output) -> Result<Vec<u8>, Error> {
		if !out.status.success() {
			return Err(format!(
				"{program} could not give the image as {kind}: {}",
				String::from_utf8_lossy(&out.stderr).trim()
			)
			.into());
		}
		Ok(out.stdout)
	}

	pub fn read() -> Result<Vec<u8>, Error> {
		if std::env::var_os("WAYLAND_DISPLAY").is_some() {
			let kind = image_kind(&listed("wl-paste", &["--list-types"])?)?;
			let out = child_of_run(Command::new("wl-paste"))
				.args(["--type", &kind])
				.output()
				.context("wl-paste could not be started")?;
			return bytes("wl-paste", &kind, out);
		}
		if std::env::var_os("DISPLAY").is_some() {
			let listed = listed("xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"])?;
			let kind = image_kind(&listed)?;
			let out = child_of_run(Command::new("xclip"))
				.args(["-selection", "clipboard", "-t", &kind, "-o"])
				.output()
				.context("xclip could not be started")?;
			return bytes("xclip", &kind, out);
		}
		Err("there is no desktop session here, so no clipboard to read".into())
	}
}

#[allow(dead_code)]
mod other {
	//! The clipboard as a PNG, written to a file by the system's own scripting.

	use super::*;

	/// The script asks for the clipboard as a PNG, writes it to `path`, and fails when it
	/// holds none.
	fn script_macos(path: &std::path::Path) -> String {
		format!(
			"set png to (the clipboard as «class PNGf»)\n\
			 set f to open for access (POSIX file \"{}\") with write permission\n\
			 write png to f\n\
			 close access f",
			path.display()
		)
	}

	fn script_other(path: &std::path::Path) -> String {
		format!(
			"Add-Type -AssemblyName System.Windows.Forms; \
			 Add-Type -AssemblyName System.Drawing; \
			 $i = [System.Windows.Forms.Clipboard]::GetImage(); \
			 if ($null -eq $i) {{ exit 3 }}; \
			 $i.Save('{}', [System.Drawing.Imaging.ImageFormat]::Png)",
			path.display()
		)
	}

	/// The program the script runs in, and how it is given one.
	fn interpreter_macos(script: &str) -> Command {
		child_of_run({
			let mut command = Command::new("osascript");
			command.arg("-e").arg(script);
			command
		})
	}

	fn interpreter_other(script: &str) -> Command {
		child_of_run({
			let mut command = Command::new("powershell");
			command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
			command
		})
	}

	#[cfg(target_os = "macos")]
	use self::interpreter_macos as interpreter;
	#[cfg(not(target_os = "macos"))]
	use self::interpreter_other as interpreter;
	#[cfg(target_os = "macos")]
	use self::script_macos as script;
	#[cfg(not(target_os = "macos"))]
	use self::script_other as script;

	pub fn read() -> Result<Vec<u8>, Error> {
		let path = std::env::temp_dir()
			.join(format!("refinery-clipboard-{}.png", std::process::id()));
		let mut command = interpreter(&script(&path));
		let name = command.get_program().to_string_lossy().into_owned();
		let out = command
			.output()
			.context(format!("{name} could not be started"))?;
		let read = std::fs::read(&path);
		let _ = std::fs::remove_file(&path);
		read.map_err(|_| {
			format!(
				"the clipboard holds no image, or it could not be read as one: {}",
				String::from_utf8_lossy(&out.stderr).trim()
			)
			.into()
		})
	}
}

#[cfg(target_os = "linux")]
use self::linux as platform;
#[cfg(not(target_os = "linux"))]
use self::other as platform;

#[cfg(test)]
mod tests;
