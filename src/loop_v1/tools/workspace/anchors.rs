//! Zero-allocation `LineHash`, strongly-typed `LineAnchor`, drift relocation, and line splitting.

use std::{fmt, num::NonZeroUsize, str::FromStr};

use rig::tool::ToolExecutionError;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

#[cfg(test)]
const SINGLE_DRIFT_RADIUS: usize = 25;
const SPAN_DRIFT_RADIUS: usize = 40;

/// Stack-allocated 1-byte FNV-1a content checksum rendered as 2 lowercase hex digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LineHash(pub u8);

impl LineHash {
	/// Compute the 1-byte folded FNV-1a checksum of `line` (ignoring trailing `\r`).
	#[inline]
	pub fn compute(line: &str) -> Self {
		let clean = line.strip_suffix('\r').unwrap_or(line);
		let mut h: u32 = 0x811c_9dc5;
		for &b in clean.as_bytes() {
			h ^= b as u32;
			h = h.wrapping_mul(0x0100_0193);
		}
		let folded = ((h >> 24) ^ (h >> 16) ^ (h >> 8) ^ h) as u8;
		Self(folded)
	}
}

impl fmt::Display for LineHash {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{:02x}", self.0)
	}
}

impl FromStr for LineHash {
	type Err = String;

	fn from_str(s: &str) -> Result<Self, Self::Err> {
		let trimmed = s.trim();
		if trimmed.len() != 2 {
			return Err(format!(
				"invalid line hash '{trimmed}': expected 2 hex digits (e.g. 'a7')"
			));
		}
		u8::from_str_radix(trimmed, 16)
			.map(Self)
			.map_err(|_| format!("invalid hex digits in line hash '{trimmed}'"))
	}
}

impl Serialize for LineHash {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

impl<'de> Deserialize<'de> for LineHash {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let s = <&str>::deserialize(deserializer)?;
		s.parse().map_err(de::Error::custom)
	}
}

/// Compute a zero-allocation [`LineHash`] for `line`.
#[inline]
pub(crate) fn line_hash(line: &str) -> LineHash {
	LineHash::compute(line)
}

/// Strongly-typed file edit anchor (`BOF`, `EOF`, or verified 1-based `LINE#HASH`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineAnchor {
	Bof,
	Eof,
	Line { line: NonZeroUsize, hash: LineHash },
}

impl LineAnchor {
	/// Verify this anchor against `lines` without auto-relocation.
	pub fn resolve_line(self, lines: &[String]) -> Result<usize, ToolExecutionError> {
		match self {
			Self::Bof | Self::Eof => Err(ToolExecutionError::other(format!(
				"anchor '{self}' is a file boundary, expected concrete 'LINE#HASH' (e.g. '42#a7')"
			))),
			Self::Line { line, hash } => {
				let line_no = line.get();
				if line_no > lines.len() {
					return Err(self.mismatch_error(lines, line_no, hash, None));
				}
				let actual = line_hash(&lines[line_no - 1]);
				if actual != hash {
					return Err(self.mismatch_error(lines, line_no, hash, Some(actual)));
				}
				Ok(line_no)
			}
		}
	}

	/// Resolve this concrete line anchor, auto-relocating within `±SINGLE_DRIFT_RADIUS`
	/// when a non-trivial line (`>= 4` trimmed chars) matches `#hash` uniquely.
	/// Returns `(resolved_line, Some(orig_line))` when relocated.
	#[cfg(test)]
	pub fn resolve_line_relocated(
		self,
		lines: &[String],
	) -> Result<(usize, Option<usize>), ToolExecutionError> {
		match self {
			Self::Bof | Self::Eof => Err(ToolExecutionError::other(format!(
				"anchor '{self}' is a file boundary, expected concrete 'LINE#HASH' (e.g. '42#a7')"
			))),
			Self::Line { line, hash } => {
				let line_no = line.get();
				let actual_at = lines.get(line_no - 1).map(|l| line_hash(l));
				if actual_at == Some(hash) {
					return Ok((line_no, None));
				}

				if !lines.is_empty() {
					let center = line_no.min(lines.len());
					let lo = center.saturating_sub(SINGLE_DRIFT_RADIUS).max(1);
					let hi = (center + SINGLE_DRIFT_RADIUS).min(lines.len());
					let candidates: Vec<usize> = (lo..=hi)
						.filter(|&n| line_hash(&lines[n - 1]) == hash)
						.collect();

					if candidates.len() == 1 {
						let target = candidates[0];
						if lines[target - 1].trim().len() >= 4 {
							return Ok((target, Some(line_no)));
						}
					}
				}

				Err(self.mismatch_error(lines, line_no, hash, actual_at))
			}
		}
	}

	fn mismatch_error(
		self,
		lines: &[String],
		line_no: usize,
		hash: LineHash,
		actual: Option<LineHash>,
	) -> ToolExecutionError {
		let nearby_matches: Vec<String> = if lines.is_empty() {
			Vec::new()
		} else {
			let center = line_no.min(lines.len());
			let lo = center.saturating_sub(SPAN_DRIFT_RADIUS).max(1);
			let hi = (center + SPAN_DRIFT_RADIUS).min(lines.len());
			(lo..=hi)
				.filter(|&n| line_hash(&lines[n - 1]) == hash)
				.take(5)
				.map(|n| format!("{n}#{hash}"))
				.collect()
		};

		let moved_hint = if !nearby_matches.is_empty() {
			format!("; nearby '#{hash}' at {}", nearby_matches.join(", "))
		} else {
			String::new()
		};

		match actual {
			Some(act) => ToolExecutionError::other(format!(
				"hash mismatch at line {line_no}: expected '#{hash}', actual '{line_no}#{act}'{moved_hint}. Nearby:\n{}",
				format_numbered_window(lines, line_no)
			)),
			None => ToolExecutionError::other(format!(
				"anchor '{self}' out of range (file has {} lines){moved_hint}. Nearby:\n{}",
				lines.len(),
				format_numbered_window(lines, line_no)
			)),
		}
	}
}

/// Resolve an inclusive `(start, end)` concrete anchor span with drift auto-relocation.
#[allow(clippy::type_complexity)]
#[cfg(test)]
pub(crate) fn resolve_span_relocated(
	start: LineAnchor,
	end: Option<LineAnchor>,
	lines: &[String],
) -> Result<(usize, usize, Option<(usize, usize)>), ToolExecutionError> {
	let Some(end_anchor) = end else {
		let (s_line, reloc) = start.resolve_line_relocated(lines)?;
		return Ok((s_line, s_line, reloc.map(|orig| (orig, s_line))));
	};

	if let (
		LineAnchor::Line {
			line: s_nz,
			hash: sh,
		},
		LineAnchor::Line {
			line: e_nz,
			hash: eh,
		},
	) = (start, end_anchor)
	{
		let s_orig = s_nz.get();
		let e_orig = e_nz.get();
		if e_orig >= s_orig {
			let span_offset = e_orig - s_orig;
			if e_orig <= lines.len()
				&& line_hash(&lines[s_orig - 1]) == sh
				&& line_hash(&lines[e_orig - 1]) == eh
			{
				return Ok((s_orig, e_orig, None));
			}

			if lines.len() > span_offset {
				let max_start = lines.len() - span_offset;
				let center = s_orig.min(max_start).max(1);
				let lo = center.saturating_sub(SPAN_DRIFT_RADIUS).max(1);
				let hi = (center + SPAN_DRIFT_RADIUS).min(max_start);
				let matches: Vec<usize> = (lo..=hi)
					.filter(|&cand| {
						line_hash(&lines[cand - 1]) == sh
							&& line_hash(&lines[cand - 1 + span_offset]) == eh
					})
					.collect();

				if matches.len() == 1 {
					let new_s = matches[0];
					let new_e = new_s + span_offset;
					return Ok((new_s, new_e, Some((s_orig, new_s))));
				}
			}
		}
	}

	let (s_line, s_reloc) = start.resolve_line_relocated(lines)?;
	let (e_line, e_reloc) = end_anchor.resolve_line_relocated(lines)?;
	if e_line < s_line {
		return Err(ToolExecutionError::other(format!(
			"edit `end` line ({e_line}) is before `start` line ({s_line})"
		)));
	}
	Ok((
		s_line,
		e_line,
		s_reloc
			.map(|orig| (orig, s_line))
			.or_else(|| e_reloc.map(|orig| (orig, e_line))),
	))
}

impl fmt::Display for LineAnchor {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Bof => f.write_str("BOF"),
			Self::Eof => f.write_str("EOF"),
			Self::Line { line, hash } => write!(f, "{line}#{hash}"),
		}
	}
}

impl FromStr for LineAnchor {
	type Err = String;

	fn from_str(raw: &str) -> Result<Self, Self::Err> {
		let trimmed = raw.trim();
		if trimmed.eq_ignore_ascii_case("BOF") {
			return Ok(Self::Bof);
		}
		if trimmed.eq_ignore_ascii_case("EOF") {
			return Ok(Self::Eof);
		}
		let Some((line_str, hash_str)) = trimmed.split_once('#') else {
			return Err(format!(
				"invalid anchor '{trimmed}': expected 'LINE#HASH' (e.g. '42#a7'), 'BOF', or 'EOF'"
			));
		};
		let line_no: usize = line_str.trim().parse().map_err(|_| {
			format!(
				"invalid line number in anchor '{trimmed}': expected 1-based integer before '#'"
			)
		})?;
		let line = NonZeroUsize::new(line_no).ok_or_else(|| {
			format!("line number in anchor '{trimmed}' must be >= 1 (1-based)")
		})?;
		let hash: LineHash = hash_str.parse()?;
		Ok(Self::Line { line, hash })
	}
}

impl Serialize for LineAnchor {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

impl<'de> Deserialize<'de> for LineAnchor {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let s = String::deserialize(deserializer)?;
		s.parse().map_err(de::Error::custom)
	}
}

/// Borrowed line view of a text file preserving its original line ending convention.
pub(crate) struct SplitText<'a> {
	pub lines: Vec<&'a str>,
	pub newline: &'static str,
	pub trailing_newline: bool,
}

/// Split file contents into borrowed lines while recording CRLF/LF style and trailing newline state.
pub(crate) fn split_file_lines(content: &str) -> SplitText<'_> {
	let newline = if content.contains("\r\n") {
		"\r\n"
	} else {
		"\n"
	};
	let trailing_newline = content.ends_with('\n');
	if content.is_empty() {
		return SplitText {
			lines: Vec::new(),
			newline,
			trailing_newline: false,
		};
	}
	let trimmed = content
		.strip_suffix("\r\n")
		.or_else(|| content.strip_suffix('\n'))
		.unwrap_or(content);
	let lines = trimmed
		.split('\n')
		.map(|l| l.strip_suffix('\r').unwrap_or(l))
		.collect();
	SplitText {
		lines,
		newline,
		trailing_newline,
	}
}

/// Count logical lines in `content` without allocating a `Vec<&str>`.
pub(crate) fn count_file_lines(content: &str) -> usize {
	if content.is_empty() {
		return 0;
	}
	let trimmed = content
		.strip_suffix("\r\n")
		.or_else(|| content.strip_suffix('\n'))
		.unwrap_or(content);
	trimmed.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1
}

/// Format 1-based inclusive line span `lo..=hi` with `LINE#HASH|text` anchors.
pub(crate) fn format_numbered_range(lines: &[String], lo: usize, hi: usize) -> String {
	if lines.is_empty() || lo == 0 || lo > hi || lo > lines.len() {
		return String::new();
	}
	let clamped_hi = hi.min(lines.len());
	(lo..=clamped_hi)
		.map(|n| {
			let text = &lines[n - 1];
			format!("{n}#{}|{text}", line_hash(text))
		})
		.collect::<Vec<_>>()
		.join("\n")
}

/// Format a small 5-line `LINE#HASH|text` diagnostic window around `center_line`.
pub(crate) fn format_numbered_window(lines: &[String], center_line: usize) -> String {
	if lines.is_empty() {
		return "(file is empty)".to_string();
	}
	let clamped = center_line.clamp(1, lines.len());
	let lo = clamped.saturating_sub(2).max(1);
	let hi = (clamped + 2).min(lines.len());
	format_numbered_range(lines, lo, hi)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn line_hash_and_line_anchor_serde_roundtrip() {
		let h1 = line_hash("fn main() {");
		let h2 = line_hash("fn main() {\r");
		assert_eq!(h1, h2);
		assert_eq!(h1.to_string().len(), 2);

		let anchor_str = format!("\"2#{h1}\"");
		let parsed: LineAnchor = serde_json::from_str(&anchor_str).unwrap();
		assert_eq!(serde_json::to_string(&parsed).unwrap(), anchor_str);

		let bof: LineAnchor = serde_json::from_str("\"bof\"").unwrap();
		assert_eq!(bof, LineAnchor::Bof);
		assert!(serde_json::from_str::<LineAnchor>("\"0#aa\"").is_err());
		assert!(serde_json::from_str::<LineAnchor>("\"2#zz\"").is_err());
	}

	#[test]
	fn line_anchor_reports_hash_mismatch_with_actual_anchor() {
		let lines = vec!["alpha".to_string(), "beta".to_string()];
		let good: LineAnchor = format!("2#{}", line_hash("beta")).parse().unwrap();
		assert_eq!(good.resolve_line(&lines).unwrap(), 2);

		let bad: LineAnchor = "2#ff".parse().unwrap();
		let err = bad.resolve_line(&lines).unwrap_err().to_string();
		assert!(err.contains("hash mismatch at line 2"));
		assert!(err.contains(&good.to_string()));
	}

	#[test]
	fn line_anchor_relocates_unique_drifted_single_and_span_anchors() {
		let lines: Vec<String> = vec![
			"// inserted header 1",
			"// inserted header 2",
			"pub fn compute_value(x: i32) -> i32 {",
			"\tx + 1",
			"}",
		]
		.into_iter()
		.map(str::to_string)
		.collect();

		let drifted_fn: LineAnchor =
			format!("1#{}", line_hash("pub fn compute_value(x: i32) -> i32 {"))
				.parse()
				.unwrap();
		assert_eq!(
			drifted_fn.resolve_line_relocated(&lines).unwrap(),
			(3, Some(1))
		);

		let drifted_end: LineAnchor = format!("3#{}", line_hash("}")).parse().unwrap();
		assert_eq!(
			resolve_span_relocated(drifted_fn, Some(drifted_end), &lines).unwrap(),
			(3, 5, Some((1, 3)))
		);
	}

	#[test]
	fn count_file_lines_matches_split_file_lines_across_edge_cases() {
		let samples = [
			"",
			"\n",
			"\r\n",
			"single",
			"single\n",
			"single\r\n",
			"a\nb",
			"a\nb\n",
			"a\r\nb\r\n",
			"a\n\nc\n",
		];
		for sample in samples {
			assert_eq!(
				count_file_lines(sample),
				split_file_lines(sample).lines.len(),
				"mismatch for {sample:?}"
			);
		}
	}
}
