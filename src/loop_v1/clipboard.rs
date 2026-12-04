//! An image from the system clipboard, to go with the next prompt.

use std::process::Command;

use rig::message::{DocumentSourceKind, Image, ImageMediaType, UserContent};

/// The most an image from the clipboard may weigh, before it is encoded for the model.
const MAX_BYTES: usize = 12 * 1024 * 1024;

/// The kinds of image asked of the clipboard first, best known first.
const PREFERRED: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/// An image read from the system clipboard.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ClipboardImage {
	bytes: Vec<u8>,
	media_type: ImageMediaType,
	width: Option<u32>,
	height: Option<u32>,
}

impl ClipboardImage {
	/// The image in the system clipboard, if it holds one. A program is started and waited for,
	/// so this belongs on a blocking thread.
	pub fn read() -> Result<Self, String> {
		Self::from_bytes(platform::read()?)
	}

	/// An image from bytes, if they are one of a kind a model here reads.
	pub(crate) fn from_bytes(bytes: Vec<u8>) -> Result<Self, String> {
		if bytes.is_empty() {
			return Err("the clipboard image is empty".to_string());
		}
		if bytes.len() > MAX_BYTES {
			return Err(format!(
				"the image is {:.1} MB, more than the 12 MB a prompt can carry",
				bytes.len() as f64 / (1024.0 * 1024.0)
			));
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
	pub(crate) fn describe(&self) -> String {
		match (self.width, self.height) {
			(Some(width), Some(height)) => {
				format!("{width}×{height} {}", self.media_type.extension())
			}
			_ => self.media_type.extension().to_string(),
		}
	}

	/// The image as the model reads it.
	pub(crate) fn to_content(&self) -> UserContent {
		UserContent::Image(Image {
			data: DocumentSourceKind::Base64(base64(&self.bytes)),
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

/// Standard base64, with padding, as an image goes into a prompt.
fn base64(bytes: &[u8]) -> String {
	const ALPHABET: &[u8; 64] =
		b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
	let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
	for chunk in bytes.chunks(3) {
		let trio = [
			chunk[0],
			chunk.get(1).copied().unwrap_or(0),
			chunk.get(2).copied().unwrap_or(0),
		];
		let n = (u32::from(trio[0]) << 16) | (u32::from(trio[1]) << 8) | u32::from(trio[2]);
		out.push(char::from(ALPHABET[(n >> 18 & 63) as usize]));
		out.push(char::from(ALPHABET[(n >> 12 & 63) as usize]));
		out.push(if chunk.len() > 1 {
			char::from(ALPHABET[(n >> 6 & 63) as usize])
		} else {
			'='
		});
		out.push(if chunk.len() > 2 {
			char::from(ALPHABET[(n & 63) as usize])
		} else {
			'='
		});
	}
	out
}

#[cfg(target_os = "linux")]
mod platform {
	//! Wayland's clipboard through `wl-paste`, or X11's through `xclip`.

	use super::*;

	/// What the clipboard offers, each kind on its own line.
	fn listed(program: &str, list_args: &[&str]) -> Result<String, String> {
		let out = Command::new(program)
			.args(list_args)
			.output()
			.map_err(|error| format!("{program} could not be started: {error}"))?;
		if !out.status.success() {
			return Err(format!(
				"{program} could not read the clipboard: {}",
				String::from_utf8_lossy(&out.stderr).trim()
			));
		}
		Ok(String::from_utf8_lossy(&out.stdout).into_owned())
	}

	/// The kind of image to ask for: the best known one it offers, or any image at all.
	fn image_kind(types: &str) -> Result<String, String> {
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
	}

	/// The bytes the program gave, or why it gave none.
	fn bytes(program: &str, kind: &str, out: std::process::Output) -> Result<Vec<u8>, String> {
		if !out.status.success() {
			return Err(format!(
				"{program} could not give the image as {kind}: {}",
				String::from_utf8_lossy(&out.stderr).trim()
			));
		}
		Ok(out.stdout)
	}

	pub fn read() -> Result<Vec<u8>, String> {
		if std::env::var_os("WAYLAND_DISPLAY").is_some() {
			let kind = image_kind(&listed("wl-paste", &["--list-types"])?)?;
			let out = Command::new("wl-paste")
				.args(["--type", &kind])
				.output()
				.map_err(|error| format!("wl-paste could not be started: {error}"))?;
			return bytes("wl-paste", &kind, out);
		}
		if std::env::var_os("DISPLAY").is_some() {
			let listed = listed("xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"])?;
			let kind = image_kind(&listed)?;
			let out = Command::new("xclip")
				.args(["-selection", "clipboard", "-t", &kind, "-o"])
				.output()
				.map_err(|error| format!("xclip could not be started: {error}"))?;
			return bytes("xclip", &kind, out);
		}
		Err("there is no desktop session here, so no clipboard to read".to_string())
	}
}

#[cfg(not(target_os = "linux"))]
mod platform {
	//! The clipboard as a PNG, written to a file by the system's own scripting.

	use super::*;

	/// The script asks for the clipboard as a PNG, writes it to `path`, and fails when it
	/// holds none.
	#[cfg(target_os = "macos")]
	fn script(path: &std::path::Path) -> String {
		format!(
			"set png to (the clipboard as «class PNGf»)\n\
			 set f to open for access (POSIX file \"{}\") with write permission\n\
			 write png to f\n\
			 close access f",
			path.display()
		)
	}

	#[cfg(not(target_os = "macos"))]
	fn script(path: &std::path::Path) -> String {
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
	#[cfg(target_os = "macos")]
	fn interpreter(script: &str) -> Command {
		let mut command = Command::new("osascript");
		command.arg("-e").arg(script);
		command
	}

	#[cfg(not(target_os = "macos"))]
	fn interpreter(script: &str) -> Command {
		let mut command = Command::new("powershell");
		command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
		command
	}

	pub fn read() -> Result<Vec<u8>, String> {
		let path = std::env::temp_dir()
			.join(format!("refinery-clipboard-{}.png", std::process::id()));
		let mut command = interpreter(&script(&path));
		let name = command.get_program().to_string_lossy().into_owned();
		let out = command
			.output()
			.map_err(|error| format!("{name} could not be started: {error}"))?;
		let read = std::fs::read(&path);
		let _ = std::fs::remove_file(&path);
		read.map_err(|_| {
			format!(
				"the clipboard holds no image, or it could not be read as one: {}",
				String::from_utf8_lossy(&out.stderr).trim()
			)
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The first bytes of a PNG of `width` by `height`, which is where its size is kept.
	fn png(width: u32, height: u32) -> Vec<u8> {
		let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
		bytes.extend_from_slice(&13u32.to_be_bytes());
		bytes.extend_from_slice(b"IHDR");
		bytes.extend_from_slice(&width.to_be_bytes());
		bytes.extend_from_slice(&height.to_be_bytes());
		bytes
	}

	#[test]
	fn base64_is_the_standard_one_with_padding() {
		assert_eq!(base64(b""), "");
		assert_eq!(base64(b"f"), "Zg==");
		assert_eq!(base64(b"fo"), "Zm8=");
		assert_eq!(base64(b"foo"), "Zm9v");
		assert_eq!(base64(b"foob"), "Zm9vYg==");
		assert_eq!(base64(b"fooba"), "Zm9vYmE=");
		assert_eq!(base64(b"foobar"), "Zm9vYmFy");
	}

	#[test]
	fn an_image_knows_its_kind_and_its_size() {
		assert_eq!(
			ClipboardImage::from_bytes(png(1100, 496))
				.unwrap()
				.describe(),
			"1100×496 png"
		);

		// A JPEG whose frame header comes after a comment segment.
		let mut jpeg = b"\xff\xd8\xff\xfe\x00\x04ab".to_vec();
		jpeg.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
		jpeg.extend_from_slice(&480u16.to_be_bytes());
		jpeg.extend_from_slice(&640u16.to_be_bytes());
		assert_eq!(
			ClipboardImage::from_bytes(jpeg).unwrap().describe(),
			"640×480 jpg"
		);

		// A GIF keeps its size as two little-endian pairs after the signature.
		let mut gif = b"GIF89a".to_vec();
		gif.extend_from_slice(&320u16.to_le_bytes());
		gif.extend_from_slice(&200u16.to_le_bytes());
		assert_eq!(
			ClipboardImage::from_bytes(gif).unwrap().describe(),
			"320×200 gif"
		);

		// A WebP with the extended header keeps each way as three bytes, one less than the size.
		let mut webp = b"RIFF\x00\x00\x00\x00WEBPVP8X\x00\x00\x00\x00".to_vec();
		webp.extend_from_slice(&[0x00; 4]); // flags, then three reserved bytes
		webp.extend_from_slice(&[0xFF, 0x03, 0x00]); // 1023, so 1024 wide
		webp.extend_from_slice(&[0xFF, 0x01, 0x00]); // 511, so 512 high
		assert_eq!(
			ClipboardImage::from_bytes(webp).unwrap().describe(),
			"1024×512 webp"
		);
	}

	#[test]
	fn what_is_not_an_image_says_so() {
		assert!(
			ClipboardImage::from_bytes(Vec::new())
				.unwrap_err()
				.contains("empty")
		);
		assert!(
			ClipboardImage::from_bytes(b"plain text".to_vec())
				.unwrap_err()
				.contains("png, jpeg, gif and webp")
		);
		assert!(
			ClipboardImage::from_bytes(vec![0xFF; MAX_BYTES + 1])
				.unwrap_err()
				.contains("more than the 12 MB")
		);
	}

	#[test]
	fn the_image_goes_to_the_model_as_base64_of_its_kind() {
		let UserContent::Image(image) =
			ClipboardImage::from_bytes(png(1, 1)).unwrap().to_content()
		else {
			panic!("not an image");
		};
		assert_eq!(image.media_type, Some(ImageMediaType::PNG));
		assert_eq!(image.data, DocumentSourceKind::Base64(base64(&png(1, 1))));
	}
}
