//! How a name is folded for comparing, and how well one name fits another: the same words, one
//! word inside another, a person's family and given names, or a letter or few apart.

use crate::loop_v1::tools::osint::edits;

/// A name as it is compared.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Folded {
	words: Vec<String>,
	/// The name without its spaces, for a spelling that differs by a letter.
	pub(super) letters: String,
}

impl Folded {
	pub(super) fn new(name: &str) -> Self {
		let text = fold(name);
		Self {
			words: text.split_whitespace().map(str::to_string).collect(),
			letters: text.replace(' ', ""),
		}
	}

	pub(super) fn is_empty(&self) -> bool {
		self.letters.is_empty()
	}
}

/// A name in small letters, its accents folded and its punctuation as spaces. `&` is `and`.
pub(super) fn fold(name: &str) -> String {
	let mut out = String::with_capacity(name.len());
	for c in name.chars() {
		match c {
			'&' => out.push_str(" and "),
			c if c.is_alphanumeric() => match accentless(c) {
				Some(plain) => out.push_str(plain),
				None => out.extend(c.to_lowercase()),
			},
			_ => out.push(' '),
		}
	}
	out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A Latin letter without its accent, where this knows one; any other letter stays.
fn accentless(c: char) -> Option<&'static str> {
	// The accented letters, each with the plain one it stands for.
	const PLAIN: [(&str, &str); 18] = [
		("a", "ÀÁÂÃÄÅàáâãäåĂăĀāĄą"),
		("ae", "Ææ"),
		("c", "ÇçĆćĈĉČč"),
		("d", "ĎďĐđ"),
		("e", "ÈÉÊËèéêëĒēĖėĘęĚě"),
		("g", "Ğğ"),
		("i", "ÌÍÎÏìíîïĪīĮį"),
		("l", "Łł"),
		("n", "ÑñŃńŇň"),
		("oe", "Œœ"),
		("o", "ÒÓÔÕÖØòóôõöøŐőŌō"),
		("r", "Řř"),
		("ss", "ß"),
		("s", "ŚśŠšŞşȘș"),
		("t", "ŤťŢţȚț"),
		("u", "ÙÚÛÜùúûüŰűŪūŮů"),
		("y", "Ýýÿ"),
		("z", "ŹźŻżŽž"),
	];
	PLAIN
		.iter()
		.find(|(_, accented)| accented.contains(c))
		.map(|(plain, _)| *plain)
}

/// How many single-letter edits a name of `len` letters may differ by and still be one name.
pub(super) fn allowed(len: usize) -> usize {
	match len {
		0..=4 => 0,
		5..=8 => 1,
		9..=16 => 2,
		_ => 3,
	}
}

/// The same word, or one a letter or few away from it. A short word is only ever the same word.
fn same_or_near(a: &str, b: &str) -> bool {
	a == b || near(a, b)
}

pub(super) fn near(a: &str, b: &str) -> bool {
	let room = allowed(a.len().max(b.len()));
	room > 0 && a.len().abs_diff(b.len()) <= room && edits(a, b) <= room
}

/// Whether two names have the same words, in whatever order.
fn same_words(a: &[String], b: &[String]) -> bool {
	a.len() == b.len() && a.iter().all(|word| b.contains(word))
}

/// How well a name on a list fits the one asked about. The lower, the closer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Fit {
	/// The same name, or the same words in another order.
	Match,
	/// Every word of one is in the other, one word is inside another, or a letter or few differ.
	Possible(u8),
}

/// `None` when the two names have nothing to do with each other. `family` and `given` are a
/// person's, where the list divides them.
pub(super) fn compare(
	asked: &Folded,
	named: &Folded,
	family: Option<(&str, &str)>,
) -> Option<Fit> {
	if asked.letters == named.letters || same_words(&asked.words, &named.words) {
		return Some(Fit::Match);
	}
	let inside = |short: &[String], long: &[String]| {
		short.len() >= 2 && short.iter().all(|word| long.contains(word))
	};
	if inside(&asked.words, &named.words) || inside(&named.words, &asked.words) {
		return Some(Fit::Possible(1));
	}
	// One word of some length inside another: `gazprom` in `GAZPROMBANK`.
	if asked.words.len() == 1
		&& asked.letters.len() >= 5
		&& named.letters.contains(&asked.letters)
	{
		return Some(Fit::Possible(2));
	}
	if let Some((family, given)) = family
		&& !given.is_empty()
		&& asked.words.iter().any(|word| same_or_near(word, family))
		&& asked.words.iter().any(|word| same_or_near(word, given))
	{
		return Some(Fit::Possible(2));
	}
	// The same letters, a letter or few apart, the spaces aside.
	let room = allowed(asked.letters.len().max(named.letters.len()));
	if room > 0
		&& asked.letters.len().abs_diff(named.letters.len()) <= room
		&& edits(&asked.letters, &named.letters) <= room
	{
		return Some(Fit::Possible(3));
	}
	None
}
