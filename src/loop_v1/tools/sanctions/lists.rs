//! The OFAC SDN list and the UN consolidated list, as their XML is read: an entry with its names
//! and what else the list says about it, and the entries that fit a name, nearest first.

use super::names::{Fit, Folded, compare, fold};
use crate::loop_v1::tools::{
	osint::cut,
	xml::{Tree, first, trees},
};

/// One entry of a list: a name, its alternate names, and what else the list says.
#[derive(Debug, Clone)]
pub(super) struct Entry {
	/// Its name as the list writes it.
	pub(super) name: String,
	pub(super) aliases: Vec<String>,
	/// A person's family name and given names, where the list divides them.
	pub(super) family: Option<(String, String)>,
	/// What else the list says about it.
	pub(super) said: String,
}

/// A list as it was published.
#[derive(Debug, Clone)]
pub(crate) struct List {
	pub(super) name: &'static str,
	pub(super) published: String,
	pub(super) entries: Vec<Entry>,
}

/// An entry that has to do with a name: which entry, how close, and which of its names did.
pub(super) struct Hit<'a> {
	pub(super) entry: &'a Entry,
	/// `None` for a match; the nearer, the lower, for a possible match.
	pub(super) score: Option<u8>,
	/// The alternate name that fit, when it was not the entry's own.
	pub(super) as_named: Option<&'a str>,
}

impl List {
	/// The list as a header names it.
	pub(super) fn said(&self, stale: bool) -> String {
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
	pub(super) fn find(&self, asked: &Folded) -> Vec<Hit<'_>> {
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
pub(super) fn sdn(xml: &str) -> Result<List, String> {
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
pub(super) fn un(xml: &str) -> Result<List, String> {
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
