//! Standard base64 with padding: the form an image takes going into a prompt, and the form a
//! generated image comes back in.
use crate::Error;

pub fn encode(bytes: &[u8]) -> String {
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

/// The bytes of standard base64. Whitespace is ignored, padding may be left off, and the
/// URL-safe alphabet reads the same as the standard one.
pub fn decode(text: &str) -> Result<Vec<u8>, Error> {
	fn value(byte: u8) -> Result<u8, Error> {
		Ok(match byte {
			b'A'..=b'Z' => byte - b'A',
			b'a'..=b'z' => byte - b'a' + 26,
			b'0'..=b'9' => byte - b'0' + 52,
			b'+' | b'-' => 62,
			b'/' | b'_' => 63,
			_ => return Err(format!("'{}' is not base64", byte as char).into()),
		})
	}
	let mut out = Vec::with_capacity(text.len() / 4 * 3);
	let mut group = [0u8; 4];
	let mut filled = 0;
	for &byte in text.as_bytes() {
		if byte.is_ascii_whitespace() {
			continue;
		}
		if byte == b'=' {
			break;
		}
		group[filled] = value(byte)?;
		filled += 1;
		if filled == 4 {
			filled = 0;
			out.extend_from_slice(&[
				(group[0] << 2) | (group[1] >> 4),
				(group[1] << 4) | (group[2] >> 2),
				(group[2] << 6) | group[3],
			]);
		}
	}
	match filled {
		0 => {}
		// One symbol on its own carries less than a byte.
		1 => return Err("the base64 ends a symbol short".into()),
		2 => out.push((group[0] << 2) | (group[1] >> 4)),
		_ => {
			out.push((group[0] << 2) | (group[1] >> 4));
			out.push((group[1] << 4) | (group[2] >> 2));
		}
	}
	Ok(out)
}

#[cfg(test)]
mod tests;
