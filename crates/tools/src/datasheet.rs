//! `datasheet_lookup`: a part's datasheet, found through the search and read from its first page.
//!
//! The search is asked for the part's datasheet as a PDF, and an address that names the part is
//! read before the others. Page 1 is shown as the maker wrote it, and the whole datasheet is kept
//! as a source to cite and to open a page of. Nothing is said of the part that was not read from
//! the PDF, and a part no search finds is said not to be found.

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;
use url::Url;

use super::{
	osint::{cut, validate_domain},
	search::{self, Endpoints, Hit},
	web::{self, Read},
};
use refinery_base::dotenv::Keys;
use refinery_base::keys::keys;
use refinery_memory::{Origin, now};

/// How many addresses one call tries to read.
const TRIES: usize = 3;
/// How much of page 1 is shown.
const PAGE: usize = 3_200;
/// How many of the search's other hits are listed.
const LISTED: usize = 8;

#[derive(Debug, Clone, Deserialize)]
pub struct DatasheetLookupArgs {
	/// A part number, such as `TPS62840DLCR`.
	pub part: String,
	/// The maker, when the part number alone does not say: its name, or its domain such as `ti.com`.
	#[serde(default)]
	pub manufacturer: Option<String>,
}

pub struct DatasheetLookup;

tool_impl! {
	DatasheetLookup {
		name: "datasheet_lookup",
		args: DatasheetLookupArgs,
		description: "A part's datasheet by part number: the search is asked for it as a PDF, the maker's address is read, and page 1 is shown as written, with the whole datasheet kept as a source to cite and to open a page of. A limit is never quoted from anywhere but the PDF.",
		parameters: json!({"type":"object","required":["part"],"properties":{
					"part":{"type":"string","description":"A part number, such as TPS62840DLCR"},
					"manufacturer":{"type":"string","description":"The maker's name, or its domain such as ti.com, when the part number alone does not say"}
				}}),
		call: args => datasheet_lookup_in(&args, &Endpoints::live(), &keys()).await,
	}
}

/// The part number as it is asked for and compared, or why it is not one.
fn part_of(raw: &str) -> Result<String, ToolExecutionError> {
	let part = raw.trim().to_ascii_uppercase();
	if !(2..=48).contains(&part.len())
		|| !part
			.chars()
			.all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | '+' | '.'))
	{
		return Err(ToolExecutionError::other(format!(
			"a part number is 2..=48 letters and digits, with - _ / + . among them, not {:?}",
			raw.trim()
		)));
	}
	Ok(part)
}

/// The words of the search, and the site it is narrowed to when the maker is named by a domain.
fn query<'a>(part: &str, maker: Option<&'a str>) -> (String, Option<&'a str>) {
	match maker {
		Some(domain)
			if domain.contains('.')
				&& !domain.contains(' ')
				&& validate_domain(domain).is_ok() =>
		{
			(format!("{part} datasheet filetype:pdf"), Some(domain))
		}
		Some(name) => (format!("{part} {name} datasheet filetype:pdf"), None),
		None => (format!("{part} datasheet filetype:pdf"), None),
	}
}

/// Whether an address is of a PDF.
fn is_pdf(address: &str) -> bool {
	address
		.split(['?', '#'])
		.next()
		.unwrap_or(address)
		.to_ascii_lowercase()
		.ends_with(".pdf")
}

/// A part number with its ending taken off, two to four characters at a time, as ordering codes
/// end in a package code. Shorter than three characters is nothing to go by.
fn stems(part: &str) -> Vec<String> {
	let chars: Vec<char> = part.chars().collect();
	(2..=4)
		.filter_map(|off| chars.len().checked_sub(off))
		.filter(|kept| *kept >= 3)
		.map(|kept| chars[..kept].iter().collect())
		.chain(std::iter::once(part.to_string()))
		.collect()
}

/// Whether an address names the part or one of its stems, without the hyphens of either.
fn names_part(address: &str, part: &str) -> bool {
	let address = address.to_ascii_lowercase().replace('-', "");
	stems(&part.to_ascii_lowercase())
		.iter()
		.any(|stem| address.contains(stem.as_str()))
}

/// The search's hits in two: its PDFs, the addresses that name the part first, and everything
/// else, each in the search's own order.
fn ranked(hits: Vec<Hit>, part: &str) -> (Vec<Hit>, Vec<Hit>) {
	let (mut pdfs, others): (Vec<Hit>, Vec<Hit>) =
		hits.into_iter().partition(|hit| is_pdf(&hit.url));
	pdfs.sort_by_key(|hit| std::cmp::Reverse(names_part(&hit.url, part)));
	(pdfs, others)
}

/// The tool's answer for given sources, so a test can give its own.
pub async fn datasheet_lookup_in(
	args: &DatasheetLookupArgs,
	endpoints: &Endpoints,
	keys: &Keys,
) -> Result<String, ToolExecutionError> {
	let part = part_of(&args.part)?;
	let maker = args
		.manufacturer
		.as_deref()
		.map(str::trim)
		.filter(|maker| !maker.is_empty());
	let (words, site) = query(&part, maker);
	let hits = search::hits_for(&words, site, 10, endpoints, keys).await?;
	let (pdfs, others) = ranked(hits, &part);
	let mut out = format!(
		"datasheet_lookup: {part}{} · asked {} · found by web_search{}\n",
		maker.map(|maker| format!(" · {maker}")).unwrap_or_default(),
		now(),
		site.map(|site| format!(" · narrowed to {site}"))
			.unwrap_or_default()
	);
	let mut failures: Vec<String> = Vec::new();
	let mut read: Option<(Url, web::Fetched, Read)> = None;
	for hit in pdfs.iter().take(TRIES) {
		let Ok(url) = Url::parse(&hit.url) else {
			failures.push(format!("{}: not an address", hit.url));
			continue;
		};
		match web::fetch(&url).await {
			Err(error) => failures.push(format!("{url}: {error}")),
			Ok(page) if !(200..300).contains(&page.status) => {
				failures.push(format!("{url}: answered {}", page.status));
			}
			Ok(page) => match web::decode(&page).await {
				Err(error) => failures.push(format!("{url}: {error}")),
				Ok(Read::Pdf(pages))
					if pages
						.first()
						.is_some_and(|first| !first.text.trim().is_empty()) =>
				{
					read = Some((url, page, Read::Pdf(pages)));
					break;
				}
				Ok(_) => failures.push(format!("{url}: no PDF with text came of it")),
			},
		}
	}
	let failures: Vec<String> = failures.iter().map(|line| keys.redact(line)).collect();
	let shown = read.as_ref().map(|(url, _, _)| url.to_string());
	// Only a PDF with text is kept above; anything else was not read, and is said so below.
	if let Some((url, page, read @ Read::Pdf(pages))) = read.as_ref() {
		let title = read.title(&page.final_url).to_string();
		if web::whole(page)
			&& let Some(id) = web::keep(&web::source(
				url.as_str(),
				page,
				Origin::Web,
				"",
				"",
				&title,
				read.units(),
			))
			.await
		{
			out.push_str(&format!(
				"[S{id}] {title} · fetched {} · a PDF of {} page(s), kept a page at a time; \
				 source_open({id}, n) reads page n of it · cite it as [S{id}]\n",
				now(),
				pages.len()
			));
		}
		// The host is named: a copy of a datasheet is not always the maker's own site.
		out.push_str(&format!(
			"page 1 of {} page(s), as {} served it, at {url}; a figure's labels come in whatever \
			 order the PDF wrote them:\n",
			pages.len(),
			url.host_str().unwrap_or("the source")
		));
		out.push_str(&cut(&pages[0].text, PAGE));
		out.push('\n');
		if !failures.is_empty() {
			out.push_str(&format!("not read before it: {}\n", failures.join("; ")));
		}
	} else {
		out.push_str(&format!(
			"no datasheet was read for {part}: {}\n",
			if failures.is_empty() {
				"the search found no PDF".to_string()
			} else {
				failures.join("; ")
			}
		));
	}
	let rest: Vec<&Hit> = pdfs
		.iter()
		.chain(&others)
		.filter(|hit| Some(hit.url.as_str()) != shown.as_deref())
		.collect();
	if !rest.is_empty() {
		out.push_str("the search's other hits:\n");
		for hit in rest.iter().take(LISTED) {
			out.push_str(&format!("  {} — {}\n", cut(&hit.title, 80), hit.url));
		}
	}
	out.push_str(
		"page 1 carries the headline figures: the description, the features and often the packages. \
		 A limit belongs with its table and the conditions it holds under, on a later page. Nothing \
		 here was guessed: what was not read from the PDF is not said.\n",
	);
	Ok(out)
}

#[cfg(test)]
#[allow(
	clippy::await_holding_lock,
	reason = "every test takes its turn with the one installed file"
)]
mod tests;
