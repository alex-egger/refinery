//! Comment- and string-skipping Rust code range scanner and identifier boundary matcher.

/// Return byte ranges `[lo, hi)` of `text` containing active Rust code (excluding `//` comments,
/// nested `/* ... */` block comments, `"..."` strings, `r#"..."#` raw strings, and char literals).
pub(crate) fn rust_code_byte_ranges(text: &str) -> Vec<(usize, usize)> {
	let bytes = text.as_bytes();
	let mut ranges = Vec::new();
	let mut code_start: Option<usize> = Some(0);
	let mut i = 0usize;

	while i < bytes.len() {
		// Line comment `//...`
		if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
			if let Some(s) = code_start.take()
				&& s < i
			{
				ranges.push((s, i));
			}
			i += 2;
			while i < bytes.len() && bytes[i] != b'\n' {
				i += 1;
			}
			code_start = Some(i);
			continue;
		}

		// Nested block comment `/* ... */`
		if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
			if let Some(s) = code_start.take()
				&& s < i
			{
				ranges.push((s, i));
			}
			let mut depth = 1usize;
			i += 2;
			while i < bytes.len() && depth > 0 {
				if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
					depth += 1;
					i += 2;
				} else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
					depth -= 1;
					i += 2;
				} else {
					i += 1;
				}
			}
			code_start = Some(i);
			continue;
		}

		// Raw string `r#"..."#` / `br#"..."#` / `cr#"..."#`
		if let Some((advance, hashes)) = try_parse_raw_string_start(bytes, i) {
			if let Some(s) = code_start.take()
				&& s < i
			{
				ranges.push((s, i));
			}
			i += advance;
			while i < bytes.len() {
				if bytes[i] == b'"'
					&& i + hashes < bytes.len()
					&& bytes[i + 1..=i + hashes].iter().all(|&b| b == b'#')
				{
					i += hashes + 1;
					break;
				}
				i += 1;
			}
			code_start = Some(i);
			continue;
		}

		// Standard string literal `"..."`
		if bytes[i] == b'"' {
			if let Some(s) = code_start.take()
				&& s < i
			{
				ranges.push((s, i));
			}
			i += 1;
			while i < bytes.len() {
				if bytes[i] == b'\\' {
					i = (i + 2).min(bytes.len());
				} else if bytes[i] == b'"' {
					i += 1;
					break;
				} else {
					i += 1;
				}
			}
			code_start = Some(i);
			continue;
		}

		// Character literal `'x'` (leaving lifetimes `'a` untouched in code!)
		if bytes[i] == b'\''
			&& let Some(advance) = try_skip_char_literal(&text[i..])
		{
			if let Some(s) = code_start.take()
				&& s < i
			{
				ranges.push((s, i));
			}
			i += advance;
			code_start = Some(i);
			continue;
		}

		i += 1;
	}

	if let Some(s) = code_start
		&& s < bytes.len()
	{
		ranges.push((s, bytes.len()));
	}
	ranges
}

pub(crate) fn find_ident_offsets(haystack: &str, needle: &str) -> Vec<usize> {
	if needle.is_empty() {
		return Vec::new();
	}
	let h_bytes = haystack.as_bytes();
	let mut offsets = Vec::new();
	let mut from = 0usize;
	while let Some(rel) = haystack[from..].find(needle) {
		let start = from + rel;
		let end = start + needle.len();
		let prev_ok = start == 0 || !is_ident_byte(h_bytes[start - 1]);
		let next_ok = end >= h_bytes.len() || !is_ident_byte(h_bytes[end]);
		if prev_ok && next_ok {
			offsets.push(start);
		}
		from = start + 1;
		while from < haystack.len() && !haystack.is_char_boundary(from) {
			from += 1;
		}
	}
	offsets
}

#[inline]
pub(crate) fn is_ident_byte(b: u8) -> bool {
	b.is_ascii_alphanumeric() || b == b'_'
}

pub(super) fn try_parse_raw_string_start(bytes: &[u8], idx: usize) -> Option<(usize, usize)> {
	if idx > 0 && (bytes[idx - 1].is_ascii_alphanumeric() || bytes[idx - 1] == b'_') {
		return None;
	}
	let r_pos = match bytes[idx] {
		b'r' => idx,
		b'b' | b'c' if bytes.get(idx + 1) == Some(&b'r') => idx + 1,
		_ => return None,
	};
	let mut p = r_pos + 1;
	let mut hashes = 0usize;
	while p < bytes.len() && bytes[p] == b'#' {
		hashes += 1;
		p += 1;
	}
	if bytes.get(p) == Some(&b'"') {
		Some((p + 1 - idx, hashes))
	} else {
		None
	}
}

pub(super) fn try_skip_char_literal(tail: &str) -> Option<usize> {
	let rest = tail.strip_prefix('\'')?;
	if let Some(after_slash) = rest.strip_prefix('\\') {
		let mut chars = after_slash.char_indices();
		let (_, first_escaped) = chars.next()?;
		let search_from = 2 + first_escaped.len_utf8();
		let close_rel = tail[search_from..].find('\'')?;
		if close_rel <= 10 {
			return Some(search_from + close_rel + 1);
		}
		None
	} else {
		let mut chars = rest.chars();
		let ch = chars.next()?;
		if ch != '\'' && chars.next() == Some('\'') {
			Some(1 + ch.len_utf8() + 1)
		} else {
			None
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rust_code_ranges_skip_comments_and_strings_while_preserving_lifetimes() {
		let code = "// target_id in comment\nlet s = \"target_id\";\nfn use_it<'target_id>(target_id: usize) -> usize { target_id }\n";
		let ranges = rust_code_byte_ranges(code);
		let mut hits = Vec::new();
		for (lo, hi) in ranges {
			for off in find_ident_offsets(&code[lo..hi], "target_id") {
				hits.push(lo + off);
			}
		}
		assert_eq!(hits.len(), 3);
	}
}
