//! `sanctions_check`: whether a name is on the OFAC SDN list or on the UN's consolidated list.
//!
//! It answers match, possible match or no match, and never that a name is cleared. Each list is
//! kept for a day under the cache, so a check does not download it each time. The answer says
//! which lists it read, as of which day, and which lists it did not.

use std::{
	collections::HashMap,
	path::{Path, PathBuf},
	sync::{Arc, LazyLock, Mutex},
	time::Duration,
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
	http,
	osint::cut,
	osint::edits,
	xml::{Tree, first, trees},
};
use crate::loop_v1::memory::now;

/// How long a copy of a list is used before it is downloaded again.
const FRESH_FOR: Duration = Duration::from_secs(86_400);
/// The most one list is read to. The SDN list is 30 MB.
const MAX_LIST_BYTES: usize = 64 * 1024 * 1024;
/// A download of that size may take its time.
const PATIENCE: Duration = Duration::from_secs(240);
/// The most entries of each class an answer shows.
const SHOWN: usize = 10;

/// Where each list is published. The real one; a test gives its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoints {
	pub sdn: String,
	pub un: String,
}

impl Endpoints {
	pub(crate) fn live() -> Self {
		Self {
			sdn: "https://www.treasury.gov/ofac/downloads/sdn.xml".to_string(),
			un: "https://scsanctions.un.org/resources/xml/en/consolidated.xml".to_string(),
		}
	}
}

/// `~/.cache/refinery/sanctions`: where the lists are kept for a day.
fn cache_dir() -> PathBuf {
	crate::loop_v1::local::cache_dir()
		.unwrap_or_else(|| std::env::temp_dir().join("refinery"))
		.join("sanctions")
}

// ---------------------------------------------------------------------------------------
// Names as they are compared
// ---------------------------------------------------------------------------------------

/// A name as it is compared.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Folded {
	words: Vec<String>,
	/// The name without its spaces, for a spelling that differs by a letter.
	letters: String,
}

impl Folded {
	fn new(name: &str) -> Self {
		let text = fold(name);
		Self {
			words: text.split_whitespace().map(str::to_string).collect(),
			letters: text.replace(' ', ""),
		}
	}

	fn is_empty(&self) -> bool {
		self.letters.is_empty()
	}
}

/// A name in small letters, its accents folded and its punctuation as spaces. `&` is `and`.
fn fold(name: &str) -> String {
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
fn allowed(len: usize) -> usize {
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

fn near(a: &str, b: &str) -> bool {
	let room = allowed(a.len().max(b.len()));
	room > 0 && a.len().abs_diff(b.len()) <= room && edits(a, b) <= room
}

/// Whether two names have the same words, in whatever order.
fn same_words(a: &[String], b: &[String]) -> bool {
	a.len() == b.len() && a.iter().all(|word| b.contains(word))
}

/// How well a name on a list fits the one asked about. The lower, the closer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
	/// The same name, or the same words in another order.
	Match,
	/// Every word of one is in the other, one word is inside another, or a letter or few differ.
	Possible(u8),
}

/// `None` when the two names have nothing to do with each other. `family` and `given` are a
/// person's, where the list divides them.
fn compare(asked: &Folded, named: &Folded, family: Option<(&str, &str)>) -> Option<Fit> {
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

// ---------------------------------------------------------------------------------------
// The lists
// ---------------------------------------------------------------------------------------

/// One entry of a list: a name, its alternate names, and what else the list says.
#[derive(Debug, Clone)]
struct Entry {
	/// Its name as the list writes it.
	name: String,
	aliases: Vec<String>,
	/// A person's family name and given names, where the list divides them.
	family: Option<(String, String)>,
	/// What else the list says about it.
	said: String,
}

/// A list as it was published.
#[derive(Debug, Clone)]
pub(crate) struct List {
	name: &'static str,
	published: String,
	entries: Vec<Entry>,
}

/// An entry that has to do with a name: which entry, how close, and which of its names did.
struct Hit<'a> {
	entry: &'a Entry,
	/// `None` for a match; the nearer, the lower, for a possible match.
	score: Option<u8>,
	/// The alternate name that fit, when it was not the entry's own.
	as_named: Option<&'a str>,
}

impl List {
	/// The list as a header names it.
	fn said(&self, stale: bool) -> String {
		format!(
			"{} (published {}, {} entries{})",
			self.name,
			self.published,
			self.entries.len(),
			if stale {
				", a copy older than a day"
			} else {
				""
			}
		)
	}

	/// Every entry that has to do with a name: the matches, then the possible matches from the
	/// nearest.
	fn find(&self, asked: &Folded) -> Vec<Hit<'_>> {
		let mut hits = Vec::new();
		for entry in &self.entries {
			let family = entry
				.family
				.as_ref()
				.map(|(family, given)| (family.as_str(), given.as_str()));
			let mut best: Option<Hit> = None;
			for named in std::iter::once(&entry.name).chain(entry.aliases.iter()) {
				let Some(fit) = compare(asked, &Folded::new(named), family) else {
					continue;
				};
				let score = match fit {
					Fit::Match => None,
					Fit::Possible(score) => Some(score),
				};
				let closer = best.as_ref().is_none_or(|best| score < best.score);
				if closer {
					best = Some(Hit {
						entry,
						score,
						as_named: (named != &entry.name).then_some(named.as_str()),
					});
				}
			}
			hits.extend(best);
		}
		hits.sort_by_key(|hit| hit.score.unwrap_or(0));
		hits
	}
}

/// The OFAC SDN list, read flat.
fn sdn(xml: &str) -> Result<List, String> {
	// The start of a list thirty megabytes long, cut on purpose.
	let head: String = xml.chars().take(3_000).collect();
	let published = first(&head, "publshInformation")
		.map_err(|error| format!("the SDN list could not be read: {error}"))?
		.as_ref()
		.and_then(|info| info.get("Publish_Date").map(str::to_string))
		.and_then(|date| {
			// `12/02/2026` is a month, a day and a year.
			let parts: Vec<&str> = date.split('/').collect();
			(parts.len() == 3).then(|| format!("{}-{}-{}", parts[2], parts[0], parts[1]))
		})
		.unwrap_or_default();
	let entries = trees(xml, "sdnEntry")
		.map_err(|error| format!("the SDN list could not be read: {error}"))?
		.iter()
		.filter_map(sdn_entry)
		.collect();
	Ok(List {
		name: "OFAC SDN",
		published,
		entries,
	})
}

/// The SDN list writes a person as `lastName`, then `firstName`; an entity has the one name.
fn sdn_name(last: &str, first: &str) -> String {
	if first.is_empty() {
		last.to_string()
	} else {
		format!("{last}, {first}")
	}
}

fn sdn_entry(tree: &Tree) -> Option<Entry> {
	let last = tree.get("lastName")?.trim();
	if last.is_empty() {
		return None;
	}
	let first = tree.get("firstName").unwrap_or("").trim();
	let person = tree.get("sdnType") == Some("Individual");
	let aliases: Vec<String> = tree
		.groups("akaList/aka")
		.iter()
		.filter_map(|aka| {
			Some(sdn_name(
				aka.get("lastName")?.trim(),
				aka.get("firstName").unwrap_or("").trim(),
			))
		})
		.collect();
	let mut said: Vec<String> = vec![tree.get("sdnType").unwrap_or("").to_string()];
	if let Some(title) = tree.get("title").filter(|title| !title.is_empty()) {
		said.push(format!("title: {}", cut(title, 80)));
	}
	let known = |aliases: &[String]| {
		format!(
			"a.k.a. {}",
			aliases
				.iter()
				.take(3)
				.cloned()
				.collect::<Vec<_>>()
				.join(", ")
		)
	};
	if !aliases.is_empty() {
		said.push(known(&aliases));
	}
	let programs = tree.all("programList/program");
	if !programs.is_empty() {
		said.push(format!("program: {}", programs.join(", ")));
	}
	if let Some(born) = tree.groups("dateOfBirthList/dateOfBirthItem").first()
		&& let Some(born) = born.get("dateOfBirth").or_else(|| born.get("year"))
	{
		said.push(format!("born {born}"));
	}
	for address in tree.groups("addressList/address").into_iter().take(2) {
		let place: Vec<&str> = [address.get("city"), address.get("country")]
			.into_iter()
			.flatten()
			.collect();
		if !place.is_empty() {
			said.push(format!("address: {}", place.join(", ")));
		}
	}
	if let Some(nationality) = tree.all("nationalityList/nationality/country").first() {
		said.push(format!("nationality: {nationality}"));
	}
	said.push(format!("uid {}", tree.get("uid").unwrap_or("")));
	Some(Entry {
		name: sdn_name(last, first),
		family: person.then(|| (fold(last), fold(first))),
		aliases,
		said: said.join(" · "),
	})
}

/// The UN Security Council's consolidated list. A person's names are in four parts; an entity's
/// whole name is in the first.
fn un(xml: &str) -> Result<List, String> {
	// The root says when it was generated, in an attribute.
	let head: String = xml.chars().take(600).collect();
	let published = head
		.split("dateGenerated=\"")
		.nth(1)
		.and_then(|rest| rest.split('"').next())
		.and_then(|date| date.get(..10))
		.unwrap_or_default()
		.to_string();
	let mut entries = Vec::new();
	for (kind, container) in [("Individual", "INDIVIDUAL"), ("Entity", "ENTITY")] {
		let found = trees(xml, container)
			.map_err(|error| format!("the UN list could not be read: {error}"))?;
		entries.extend(found.iter().filter_map(|tree| un_entry(tree, kind)));
	}
	Ok(List {
		name: "UN consolidated list",
		published,
		entries,
	})
}

fn un_entry(tree: &Tree, kind: &'static str) -> Option<Entry> {
	let name = ["FIRST_NAME", "SECOND_NAME", "THIRD_NAME", "FOURTH_NAME"]
		.iter()
		.filter_map(|part| tree.get(part))
		.collect::<Vec<_>>()
		.join(" ");
	if name.is_empty() {
		return None;
	}
	let aliases: Vec<String> = ["INDIVIDUAL_ALIAS", "ENT_ALIAS"]
		.iter()
		.flat_map(|group| tree.groups(group))
		.filter_map(|alias| alias.get("ALIAS_NAME").map(str::to_string))
		.collect();
	let mut said: Vec<String> = vec![kind.to_string()];
	if let Some(listed) = tree.get("LISTED_ON") {
		said.push(format!("listed {listed}"));
	}
	if let Some(reference) = tree.get("REFERENCE_NUMBER") {
		said.push(format!("reference number {reference}"));
	}
	if let Some(list) = tree.get("UN_LIST_TYPE") {
		said.push(format!("list: {list}"));
	}
	if let Some(born) = tree.groups("INDIVIDUAL_DATE_OF_BIRTH").first()
		&& let Some(born) = born.get("DATE").or_else(|| born.get("YEAR"))
	{
		said.push(format!("born {born}"));
	}
	if let Some(nationality) = tree.all("NATIONALITY/VALUE").first() {
		said.push(format!("nationality: {nationality}"));
	}
	if !aliases.is_empty() {
		said.push(format!(
			"a.k.a. {}",
			aliases
				.iter()
				.take(3)
				.cloned()
				.collect::<Vec<_>>()
				.join(", ")
		));
	}
	Some(Entry {
		name,
		aliases,
		family: None,
		said: said.join(" · "),
	})
}

// ---------------------------------------------------------------------------------------
// Keeping a list for a day
// ---------------------------------------------------------------------------------------

/// The list as it was last read, by its file and the moment the file was written, so that a
/// list is parsed once for this process.
type Parsed = (u64, Arc<List>);

static PARSED: LazyLock<Mutex<HashMap<PathBuf, Parsed>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

/// What a list's file holds at `path`: the moment it was written, mixed with its length.
fn stamp_of(path: &Path) -> u64 {
	std::fs::metadata(path)
		.ok()
		.and_then(|meta| {
			let secs = meta
				.modified()
				.ok()?
				.duration_since(std::time::UNIX_EPOCH)
				.ok()?
				.as_secs();
			Some(secs ^ (meta.len() << 20))
		})
		.unwrap_or(0)
}

/// The list's bytes: the copy under the cache while it is a day old at most, else a fresh
/// download. The second says when the copy is older than a day, because today's download
/// failed; the third, that the bytes are a copy's and not a download's.
async fn download(
	url: &str,
	path: &Path,
) -> Result<(Arc<Vec<u8>>, bool, bool), ToolExecutionError> {
	let age = std::fs::metadata(path)
		.ok()
		.and_then(|meta| meta.modified().ok())
		.and_then(|written| written.elapsed().ok());
	if age.is_some_and(|age| age < FRESH_FOR)
		&& let Ok(bytes) = std::fs::read(path)
	{
		return Ok((Arc::new(bytes), false, true));
	}
	let client = http::builder()?
		.timeout(PATIENCE)
		.build()
		.map_err(|e| ToolExecutionError::other(format!("HTTP client setup failed: {e}")))?;
	let answer = http::read(
		http::send(client.get(url), "application/xml, text/xml, */*;q=0.5").await?,
		MAX_LIST_BYTES,
	)
	.await?;
	if !answer.ok() || answer.truncated {
		// An older copy still answers, and the answer says how old it is.
		if let Ok(bytes) = std::fs::read(path) {
			return Ok((Arc::new(bytes), true, true));
		}
		return Err(if answer.truncated {
			ToolExecutionError::other(format!(
				"the list was longer than the {} MiB this tool reads",
				MAX_LIST_BYTES / (1024 * 1024)
			))
		} else {
			http::refused(&answer)
		});
	}
	Ok((Arc::new(answer.body), false, false))
}

/// A list as it was last published, kept for a day under `dir`. A download is kept only once it
/// has been read whole, so a copy under the cache is always a list.
async fn kept(
	url: &str,
	path: &Path,
	parse: fn(&str) -> Result<List, String>,
) -> Result<(Arc<List>, bool), ToolExecutionError> {
	let (bytes, stale, copy) = download(url, path).await?;
	let key = path.to_path_buf();
	if copy {
		let read = PARSED
			.lock()
			.unwrap_or_else(|error| error.into_inner())
			.get(&key)
			.filter(|(written, _)| *written == stamp_of(path))
			.map(|(_, list)| Arc::clone(list));
		if let Some(list) = read {
			return Ok((list, stale));
		}
	}
	let text = std::str::from_utf8(&bytes)
		.map_err(|_| ToolExecutionError::other("the list is not text as it was published"))?;
	let list = Arc::new(parse(text).map_err(ToolExecutionError::other)?);
	if !copy {
		// Written whole before it replaces the old copy: a half file is no list.
		if let Some(dir) = path.parent()
			&& std::fs::create_dir_all(dir).is_ok()
		{
			let part = path.with_extension("part");
			if std::fs::write(&part, bytes.as_slice()).is_ok() {
				let _ = std::fs::rename(&part, path);
			}
		}
	}
	PARSED
		.lock()
		.unwrap_or_else(|error| error.into_inner())
		.insert(key, (stamp_of(path), Arc::clone(&list)));
	Ok((list, stale))
}

// ---------------------------------------------------------------------------------------
// The tool
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct SanctionsCheckArgs {
	/// A person's or an organization's name. The lists' alternate names are matched too.
	pub name: String,
}

pub struct SanctionsCheck;

impl Tool for SanctionsCheck {
	const NAME: &'static str = "sanctions_check";
	type Error = ToolExecutionError;
	type Args = SanctionsCheckArgs;
	type Output = String;

	fn description(&self) -> String {
		"Whether a name is on the OFAC SDN list or the UN Security Council's consolidated list, alternate names included. It answers match, possible match or no match, and never that a name is cleared: it says which lists it read, as of which day, and that no other list was checked."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["name"],"properties":{
			"name":{"type":"string","description":"A person's or an organization's name, in 2..200 characters"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		sanctions_check_in(&args, &Endpoints::live(), None).await
	}
}

pub(crate) async fn sanctions_check_in(
	args: &SanctionsCheckArgs,
	endpoints: &Endpoints,
	dir: Option<&Path>,
) -> Result<String, ToolExecutionError> {
	let name = args.name.trim();
	if !(2..=200).contains(&name.chars().count()) {
		return Err(ToolExecutionError::other(
			"name must contain 2..200 characters",
		));
	}
	let asked = Folded::new(name);
	if asked.is_empty() {
		return Err(ToolExecutionError::other(
			"a name has a letter or a digit in it",
		));
	}
	let dir = dir.map_or_else(cache_dir, Path::to_path_buf);
	let (ofac, ofac_stale) = kept(&endpoints.sdn, &dir.join("sdn.xml"), sdn).await?;
	let (un, un_stale) = kept(&endpoints.un, &dir.join("un.xml"), un).await?;
	let mut out = format!(
		"sanctions_check: {name:?} · {} and the {} · asked {}\n",
		ofac.said(ofac_stale),
		un.said(un_stale),
		now()
	);
	let mut matches = 0usize;
	let mut possible = 0usize;
	for (list, asked_against) in [(&ofac, &asked), (&un, &asked)] {
		let hits = list.find(asked_against);
		let exact: Vec<&Hit> = hits.iter().filter(|hit| hit.score.is_none()).collect();
		let maybes: Vec<&Hit> = hits.iter().filter(|hit| hit.score.is_some()).collect();
		matches += exact.len();
		possible += maybes.len();
		for (title, class) in [("match", exact), ("possible match", maybes)] {
			if class.is_empty() {
				continue;
			}
			out.push_str(&format!("{title} · {}:\n", list.name));
			for hit in class.iter().take(SHOWN) {
				let entry = hit.entry;
				let as_named = hit
					.as_named
					.map(|named| format!(" (as {named})"))
					.unwrap_or_default();
				out.push_str(&format!("  {}{as_named} · {}\n", entry.name, entry.said));
			}
			if class.len() > SHOWN {
				out.push_str(&format!("  [... {} more]\n", class.len() - SHOWN));
			}
		}
	}
	if matches == 0 && possible == 0 {
		out.push_str("match: none · possible match: none\n");
	}
	out.push_str(&format!(
		"{matches} match(es), {possible} possible match(es) · checked: the OFAC SDN list and the UN Security Council consolidated list · not checked: the EU's, the UK's and every other list\n"
	));
	if ofac_stale || un_stale {
		out.push_str(
			"a copy older than a day was read, because today's download failed: ask again later\n",
		);
	}
	out.push_str(
		"no match is not a clearance: the lists change by the day, a name is not an identity, and other lists are kept elsewhere\n",
	);
	out.push_str(&format!("urls: {} · {}\n", endpoints.sdn, endpoints.un));
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin::{self, Seen};

	const SDN: &str = r#"<?xml version="1.0"?><sdnList xmlns="https://sanctionslistservice.ofac.treas.gov/x">
<publshInformation><Publish_Date>12/02/2026</Publish_Date><Record_Count>4</Record_Count></publshInformation>
<sdnEntry><uid>36</uid><lastName>AEROCARIBBEAN AIRLINES</lastName><sdnType>Entity</sdnType>
<programList><program>CUBA</program></programList>
<akaList><aka><uid>12</uid><type>a.k.a.</type><category>strong</category><lastName>AERO-CARIBBEAN</lastName></aka></akaList>
<addressList><address><uid>25</uid><city>Havana</city><country>Cuba</country></address></addressList></sdnEntry>
<sdnEntry><uid>2674</uid><firstName>Abu</firstName><lastName>ABBAS</lastName><title>Director of PALESTINE LIBERATION FRONT</title><sdnType>Individual</sdnType><programList><program>SDGT</program></programList>
<akaList><aka><uid>1795</uid><type>a.k.a.</type><category>strong</category><lastName>ZAYDAN</lastName><firstName>Muhammad</firstName></aka></akaList>
<dateOfBirthList><dateOfBirthItem><uid>1000</uid><dateOfBirth>10 Dec 1948</dateOfBirth><mainEntry>true</mainEntry></dateOfBirthItem></dateOfBirthList></sdnEntry>
<sdnEntry><uid>17343</uid><lastName>AEROFLOT RUSSIAN AIRLINES</lastName><sdnType>Entity</sdnType><programList><program>RUSSIA-EO14024</program><program>UKRAINE-EO14024</program></programList><akaList><aka><type>a.k.a.</type><lastName>AEROFLOT</lastName></aka></akaList></sdnEntry>
<sdnEntry><uid>99999</uid><lastName>GAZPROMBANK OPEN JOINT STOCK COMPANY</lastName><sdnType>Entity</sdnType></sdnEntry>
</sdnList>"#;

	const UN: &str = r#"<?xml version="1.0" encoding="UTF-8"?><CONSOLIDATED_LIST dateGenerated="2026-12-05T00:00:02.286Z">
<INDIVIDUALS><INDIVIDUAL><DATAID>111497</DATAID><FIRST_NAME>AMIN</FIRST_NAME><SECOND_NAME>MUHAMMAD UL HAQ</SECOND_NAME><UN_LIST_TYPE>Al-Qaida</UN_LIST_TYPE><REFERENCE_NUMBER>QDi.002</REFERENCE_NUMBER><LISTED_ON>2001-01-25</LISTED_ON><NATIONALITY><VALUE>Afghanistan</VALUE></NATIONALITY><INDIVIDUAL_ALIAS><QUALITY>Good</QUALITY><ALIAS_NAME>Al-Haq, Amin</ALIAS_NAME></INDIVIDUAL_ALIAS><INDIVIDUAL_DATE_OF_BIRTH><TYPE_OF_DATE>EXACT</TYPE_OF_DATE><DATE>1969-06-01</DATE></INDIVIDUAL_DATE_OF_BIRTH></INDIVIDUAL></INDIVIDUALS>
<ENTITIES><ENTITY><DATAID>6908402</DATAID><FIRST_NAME>ADF</FIRST_NAME><UN_LIST_TYPE>DRC</UN_LIST_TYPE><REFERENCE_NUMBER>CDe.001</REFERENCE_NUMBER><LISTED_ON>2014-06-30</LISTED_ON><ENT_ALIAS><ALIAS_NAME>ALLIED DEMOCRATIC FORCES</ALIAS_NAME></ENT_ALIAS></ENTITY>
<ENTITY><DATAID>1</DATAID><FIRST_NAME>AEROFLOT RUSSIAN AIRLINES</FIRST_NAME><REFERENCE_NUMBER>AE.001</REFERENCE_NUMBER><LISTED_ON>2022-03-15</LISTED_ON></ENTITY></ENTITIES>
</CONSOLIDATED_LIST>"#;

	/// A directory of this test's own, removed when it ends.
	struct Scratch(PathBuf);

	impl Scratch {
		fn new(tag: &str) -> Self {
			let path = std::env::temp_dir().join(format!(
				"refinery-sanctions-{tag}-{}-{}",
				std::process::id(),
				std::time::SystemTime::now()
					.duration_since(std::time::UNIX_EPOCH)
					.unwrap()
					.as_nanos()
			));
			let _ = std::fs::remove_dir_all(&path);
			std::fs::create_dir_all(&path).unwrap();
			// The system's own path for it.
			Self(path.canonicalize().unwrap())
		}

		/// A list written as if it had been kept `days` ago.
		fn kept(&self, file: &str, text: &str, days: u64) {
			let path = self.0.join(file);
			std::fs::write(&path, text).unwrap();
			let then = std::time::SystemTime::now() - Duration::from_secs(86_400 * days);
			std::fs::File::options()
				.write(true)
				.open(&path)
				.unwrap()
				.set_modified(then)
				.unwrap();
		}

		fn has(&self, file: &str) -> bool {
			self.0.join(file).exists()
		}
	}

	impl Drop for Scratch {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	fn sources(sdn: &str, un: &str) -> (Endpoints, Seen) {
		let (base, seen) = standin::serve(vec![
			standin::route("/sdn.xml", 200, "text/xml", sdn),
			standin::route("/un.xml", 200, "application/xml", un),
			standin::route("/down.xml", 503, "text/plain", "later"),
			standin::route("/torn.xml", 200, "text/xml", "<sdnList><sdnEntry>"),
		]);
		(
			Endpoints {
				sdn: format!("{base}/sdn.xml"),
				un: format!("{base}/un.xml"),
			},
			seen,
		)
	}

	fn sibling(url: &str, path: &str) -> String {
		format!(
			"{}{path}",
			url::Url::parse(url).unwrap().origin().ascii_serialization()
		)
	}

	fn ask(name: &str) -> SanctionsCheckArgs {
		SanctionsCheckArgs {
			name: name.to_string(),
		}
	}

	#[test]
	fn a_name_is_folded_and_compared_by_words_letters_and_a_persons_own_two() {
		assert_eq!(
			fold("  Aero-Caribbean   AIRLINES! "),
			"aero caribbean airlines"
		);
		assert_eq!(fold("Société Générale & Co."), "societe generale and co");
		assert_eq!(fold("Žižkov Škoda č. 4"), "zizkov skoda c 4");
		assert_eq!(Folded::new("Ivan IVANOV").letters, "ivanivanov");
		let asked = Folded::new("Ivan Ivanov");
		assert_eq!(
			compare(&asked, &Folded::new("IVANOV, Ivan"), None),
			Some(Fit::Match)
		);
		assert_eq!(
			compare(&asked, &Folded::new("Ivan Ivanova"), None),
			Some(Fit::Possible(3))
		);
		assert_eq!(compare(&asked, &Folded::new("Ivan Petrov"), None), None);
		assert_eq!(
			compare(
				&Folded::new("Gazprom"),
				&Folded::new("GAZPROMBANK OPEN JOINT STOCK COMPANY"),
				None
			),
			Some(Fit::Possible(2))
		);
		assert_eq!(
			compare(&Folded::new("Bank"), &Folded::new("BANK ROSII"), None),
			None
		);
		// A person: the family name the same, the given name one letter off.
		assert_eq!(
			compare(
				&Folded::new("Abu Abas"),
				&Folded::new("ABBAS, Abu"),
				Some(("abbas", "abu"))
			),
			Some(Fit::Possible(2))
		);
		assert_eq!(
			compare(&Folded::new("Abu Abas"), &Folded::new("ABBAS, Abu"), None),
			None,
			"without the division it is only letters"
		);
		assert_eq!(allowed(4), 0);
		assert_eq!(allowed(12), 2);
		assert!(near("abbas", "abas"));
		assert!(!near("bank", "bonk"));
		assert!(Folded::new("!!!").is_empty());
	}

	#[test]
	fn the_two_lists_are_read_from_their_shapes() {
		let ofac = sdn(SDN).unwrap();
		assert_eq!(
			(ofac.name, ofac.published.as_str(), ofac.entries.len()),
			("OFAC SDN", "2026-12-02", 4)
		);
		let entry = &ofac.entries[0];
		assert_eq!(entry.name, "AEROCARIBBEAN AIRLINES");
		assert_eq!(entry.aliases, ["AERO-CARIBBEAN"]);
		assert_eq!(
			entry.said,
			"Entity · a.k.a. AERO-CARIBBEAN · program: CUBA · address: Havana, Cuba · uid 36"
		);
		let entry = &ofac.entries[1];
		assert_eq!(entry.name, "ABBAS, Abu");
		assert_eq!(entry.family, Some(("abbas".to_string(), "abu".to_string())));
		assert_eq!(
			entry.said,
			"Individual · title: Director of PALESTINE LIBERATION FRONT · a.k.a. ZAYDAN, Muhammad · program: SDGT · born 10 Dec 1948 · uid 2674"
		);
		assert_eq!(
			ofac.entries[2].said,
			"Entity · a.k.a. AEROFLOT · program: RUSSIA-EO14024, UKRAINE-EO14024 · uid 17343"
		);

		let united = un(UN).unwrap();
		assert_eq!(
			(united.name, united.published.as_str(), united.entries.len()),
			("UN consolidated list", "2026-12-05", 3)
		);
		assert_eq!(united.entries[0].name, "AMIN MUHAMMAD UL HAQ");
		assert_eq!(united.entries[0].aliases, ["Al-Haq, Amin"]);
		assert_eq!(
			united.entries[0].said,
			"Individual · listed 2001-01-25 · reference number QDi.002 · list: Al-Qaida · born 1969-06-01 · nationality: Afghanistan · a.k.a. Al-Haq, Amin"
		);
		assert_eq!(
			united.entries[1].said,
			"Entity · listed 2014-06-30 · reference number CDe.001 · list: DRC · a.k.a. ALLIED DEMOCRATIC FORCES"
		);

		// A list that is cut short is refused, not read as whole.
		assert!(sdn("<sdnList><sdnEntry>").is_err());
		assert_eq!(
			sdn("<html>Not found</html>").unwrap().entries.len(),
			0,
			"a page that is not a list has no entries"
		);
	}

	#[tokio::test]
	async fn a_check_answers_match_possible_match_or_none_and_names_the_lists() {
		let (endpoints, seen) = sources(SDN, UN);
		let dir = Scratch::new("fresh");
		dir.kept("sdn.xml", SDN, 0);
		dir.kept("un.xml", UN, 0);
		let found =
			sanctions_check_in(&ask("Aeroflot Russian Airlines"), &endpoints, Some(&dir.0))
				.await
				.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			found.starts_with(
				"sanctions_check: \"Aeroflot Russian Airlines\" · OFAC SDN (published 2026-12-02, 4 entries) and the UN consolidated list (published 2026-12-05, 3 entries) · asked 20"
			),
			"{found}"
		);
		assert!(
			found.contains(
				"match · OFAC SDN:\n  AEROFLOT RUSSIAN AIRLINES · Entity · a.k.a. AEROFLOT · program: RUSSIA-EO14024, UKRAINE-EO14024 · uid 17343\nmatch · UN consolidated list:\n  AEROFLOT RUSSIAN AIRLINES · Entity · listed 2022-03-15 · reference number AE.001\n2 match(es), 0 possible match(es) · checked: the OFAC SDN list and the UN Security Council consolidated list · not checked: the EU's, the UK's and every other list\n"
			),
			"{found}"
		);
		assert!(
			found.contains(
				"no match is not a clearance: the lists change by the day, a name is not an identity, and other lists are kept elsewhere\nurls: http://127.0.0.1:"
			) && found.ends_with("/un.xml\n"),
			"{found}"
		);
		// The day's copies were read; nothing was asked of the sources.
		assert!(
			seen.lock().unwrap().is_empty(),
			"a fresh copy is not downloaded again"
		);

		// An alternate name is a match, and the answer says which name it was.
		let found = sanctions_check_in(&ask("aero caribbean"), &endpoints, Some(&dir.0))
			.await
			.unwrap();
		assert!(
			found.contains(
				"match · OFAC SDN:\n  AEROCARIBBEAN AIRLINES (as AERO-CARIBBEAN) · Entity · a.k.a. AERO-CARIBBEAN · program: CUBA"
			),
			"{found}"
		);
		// A person in another order, and one letter off.
		let found = sanctions_check_in(&ask("Abu Abbas"), &endpoints, Some(&dir.0))
			.await
			.unwrap();
		assert!(
			found.contains("match · OFAC SDN:\n  ABBAS, Abu · Individual"),
			"{found}"
		);
		let found = sanctions_check_in(&ask("Abu Abas"), &endpoints, Some(&dir.0))
			.await
			.unwrap();
		assert!(
			found.contains("possible match · OFAC SDN:\n  ABBAS, Abu · Individual"),
			"{found}"
		);
		// One word inside another, and a letter off a long name.
		let found = sanctions_check_in(&ask("Gazprom"), &endpoints, Some(&dir.0))
			.await
			.unwrap();
		assert!(
			found.contains(
				"possible match · OFAC SDN:\n  GAZPROMBANK OPEN JOINT STOCK COMPANY · Entity · uid 99999"
			),
			"{found}"
		);
		let found =
			sanctions_check_in(&ask("Aeroflot Russian Airline"), &endpoints, Some(&dir.0))
				.await
				.unwrap();
		assert!(
			found.contains("0 match(es), 2 possible match(es)"),
			"{found}"
		);
		// Nothing, said as nothing, and never as cleared.
		let found = sanctions_check_in(&ask("Nobody In Particular"), &endpoints, Some(&dir.0))
			.await
			.unwrap();
		assert!(
			found.contains(
				"match: none · possible match: none\n0 match(es), 0 possible match(es)"
			),
			"{found}"
		);
		assert!(
			!found.to_lowercase().contains("cleared"),
			"it says only that it does not clear"
		);
		let long = "x".repeat(201);
		for bad in ["a", "", "   ", "!!!", long.as_str()] {
			assert!(
				sanctions_check_in(&ask(bad), &endpoints, Some(&dir.0))
					.await
					.is_err(),
				"{bad:?}"
			);
		}
	}

	#[tokio::test]
	async fn a_list_is_downloaded_once_kept_and_an_old_copy_answers_when_the_download_fails() {
		// No copy: both are downloaded, and written under the cache.
		let (endpoints, seen) = sources(SDN, UN);
		let dir = Scratch::new("download");
		assert!(!dir.has("sdn.xml"));
		sanctions_check_in(&ask("Aeroflot"), &endpoints, Some(&dir.0))
			.await
			.unwrap();
		assert!(dir.has("sdn.xml") && dir.has("un.xml"), "kept for the day");
		assert_eq!(seen.lock().unwrap().len(), 2);
		sanctions_check_in(&ask("Aeroflot"), &endpoints, Some(&dir.0))
			.await
			.unwrap();
		assert_eq!(seen.lock().unwrap().len(), 2, "the day's copy is read");

		// A copy two days old, and the source down: the old copy answers, and the answer says so.
		let dir = Scratch::new("stale");
		dir.kept("sdn.xml", SDN, 2);
		dir.kept("un.xml", UN, 0);
		let mut down = endpoints.clone();
		down.sdn = sibling(&endpoints.sdn, "/down.xml");
		let found = sanctions_check_in(&ask("Aeroflot"), &down, Some(&dir.0))
			.await
			.unwrap();
		assert!(
			found.contains(
				"OFAC SDN (published 2026-12-02, 4 entries, a copy older than a day)"
			),
			"{found}"
		);
		assert!(
			found.contains(
				"a copy older than a day was read, because today's download failed: ask again later\n"
			),
			"{found}"
		);
		assert_eq!(
			std::fs::read_to_string(dir.0.join("sdn.xml")).unwrap(),
			SDN,
			"the old copy is not replaced"
		);

		// No copy and the source down: the call fails with the source's own words.
		let dir = Scratch::new("down");
		let said = sanctions_check_in(&ask("Aeroflot"), &down, Some(&dir.0))
			.await
			.unwrap_err();
		assert!(
			said.to_string().contains("127.0.0.1 answered 503: later"),
			"{said}"
		);
		// A list that is cut short is refused and not kept.
		let mut torn = endpoints.clone();
		torn.sdn = sibling(&endpoints.sdn, "/torn.xml");
		let dir = Scratch::new("torn");
		assert!(
			sanctions_check_in(&ask("Aeroflot"), &torn, Some(&dir.0))
				.await
				.is_err()
		);
		assert!(
			!dir.has("sdn.xml"),
			"a download is kept only once it reads whole"
		);
	}

	/// Live smoke, run by hand, with no key:
	/// `cargo test --locked -- --ignored live_`
	#[tokio::test]
	#[ignore = "downloads the real lists, 30 MB"]
	async fn live_check_against_the_published_lists() {
		let endpoints = Endpoints::live();
		let started = std::time::Instant::now();
		let first =
			sanctions_check_in(&ask("Islamic Revolutionary Guard Corps"), &endpoints, None)
				.await
				.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- first call, {:?}\n{first}", started.elapsed());
		let started = std::time::Instant::now();
		for name in ["AERO-CARIBBEAN", "Abbass, Abu", "Nobody In Particular"] {
			let found = sanctions_check_in(&ask(name), &endpoints, None)
				.await
				.unwrap_or_else(|error| format!("(not answered) {error}"));
			eprintln!("--- {name}\n{found}");
		}
		eprintln!("--- three more calls: {:?}", started.elapsed());
	}

	/// The published list is thirty megabytes long and carries entries with nothing in them.
	/// Its publish date is read from the start, where the text is cut on purpose.
	#[test]
	fn the_publish_date_is_read_from_the_start_of_a_long_list() {
		let head = SDN.split("<sdnEntry>").next().unwrap();
		let filler = "<sdnEntry><uid>7</uid><lastName>FILLER ENTITY</lastName><sdnType>Entity</sdnType></sdnEntry>";
		let long = format!(
			"{head}  <sdnEntry>\n  </sdnEntry>{}{}</sdnList>",
			filler.repeat(60),
			"<sdnEntry><uid>8</uid><lastName>LAST ONE</lastName><sdnType>Entity</sdnType></sdnEntry>"
		);
		assert!(long.len() > 3_000);
		let list = sdn(&long).unwrap();
		assert_eq!(list.published, "2026-12-02");
		let names: Vec<&str> = list
			.entries
			.iter()
			.map(|entry| entry.name.as_str())
			.collect();
		assert_eq!(names.len(), 61, "{names:?}");
		assert!(names[..60].iter().all(|name| name.contains("FILLER")));
		assert!(names[60].contains("LAST ONE"), "{}", names[60]);
	}
}
