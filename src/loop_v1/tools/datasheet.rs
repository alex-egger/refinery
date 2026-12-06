//! `datasheet_lookup`: a part's datasheet, found through the search and read from its first page.
//!
//! The search is asked for the part's datasheet as a PDF, and an address that names the part is
//! read before the others. Page 1 is shown as the maker wrote it, and the whole datasheet is kept
//! as a source to cite and to open a page of. Nothing is said of the part that was not read from
//! the PDF, and a part no search finds is said not to be found.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use super::{
	osint::{cut, validate_domain},
	search::{self, Endpoints, Hit},
	web::{self, Read},
};
use crate::loop_v1::{
	dotenv::Keys,
	keys::keys,
	memory::{Origin, now},
};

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

impl Tool for DatasheetLookup {
	const NAME: &'static str = "datasheet_lookup";
	type Error = ToolExecutionError;
	type Args = DatasheetLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"A part's datasheet by part number: the search is asked for it as a PDF, the maker's address is read, and page 1 is shown as written, with the whole datasheet kept as a source to cite and to open a page of. A limit is never quoted from anywhere but the PDF."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["part"],"properties":{
			"part":{"type":"string","description":"A part number, such as TPS62840DLCR"},
			"manufacturer":{"type":"string","description":"The maker's name, or its domain such as ti.com, when the part number alone does not say"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		datasheet_lookup_in(&args, &Endpoints::live(), &keys()).await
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
pub(crate) async fn datasheet_lookup_in(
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
	if let Some((url, page, read)) = read {
		let Read::Pdf(pages) = &read else {
			unreachable!("a PDF was read")
		};
		let title = read.title(&page.final_url).to_string();
		if web::whole(&page)
			&& let Some(id) = web::keep(&web::source(
				url.as_str(),
				&page,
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
mod tests {
	use super::*;
	use crate::loop_v1::{
		memory::{Store, TAKEN, install_for_tests, reset_for_tests},
		tools::http::standin,
	};

	/// Every test takes its turn, not only the one that installs a file. A lookup that keeps a
	/// source while another test's file is installed writes to that test's pool, and a connection
	/// handed back from a runtime that has just stopped is lost to it.
	fn turn() -> std::sync::MutexGuard<'static, ()> {
		TAKEN.lock().unwrap_or_else(|error| error.into_inner())
	}

	fn hit(url: &str, title: &str) -> Hit {
		Hit {
			title: title.to_string(),
			url: url.to_string(),
			snippet: String::new(),
			date: String::new(),
		}
	}

	/// A source on this machine that answers bytes, by path.
	fn bytes(pages: Vec<(&'static str, u16, &'static str, &'static [u8])>) -> String {
		use std::io::{Read, Write};
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let base = format!("http://{}", listener.local_addr().unwrap());
		std::thread::spawn(move || {
			for stream in listener.incoming() {
				let Ok(mut stream) = stream else {
					break;
				};
				let mut buffer = [0; 2048];
				let _ = stream.read(&mut buffer);
				let line = String::from_utf8_lossy(&buffer);
				let path = line
					.split_whitespace()
					.nth(1)
					.unwrap_or("")
					.split('?')
					.next()
					.unwrap_or("")
					.to_string();
				let answer = pages
					.iter()
					.find(|(asked, ..)| *asked == path)
					.map(|(_, status, kind, body)| (*status, *kind, *body))
					.unwrap_or((404, "text/plain", b"nothing here".as_slice()));
				let _ = write!(
					stream,
					"HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: \
					 close\r\n\r\n",
					answer.0,
					answer.1,
					answer.2.len()
				);
				let _ = stream.write_all(answer.2);
			}
		});
		base
	}

	fn datasheet() -> Vec<u8> {
		let (bytes, ..) = crate::loop_v1::tools::pdf::render_text_pdf(
			"TPS62840 1.8-V to 6.5-V, 750-mA step-down converter\n1 Features\nInput voltage \
			 range VIN from 1.8 V to 6.5 V\nSON-8 packages",
			"TPS62840 datasheet",
		)
		.unwrap();
		bytes
	}

	fn args(part: &str, manufacturer: Option<&str>) -> DatasheetLookupArgs {
		DatasheetLookupArgs {
			part: part.to_string(),
			manufacturer: manufacturer.map(str::to_string),
		}
	}

	fn sources(results: String) -> Endpoints {
		let (search, seen) = standin::serve(vec![standin::route(
			"/html",
			200,
			"text/html; charset=utf-8",
			&results,
		)]);
		let _ = seen;
		Endpoints {
			duckduckgo: format!("{search}/html"),
			..Endpoints::live()
		}
	}

	#[tokio::test]
	async fn a_datasheet_is_found_ranked_read_from_its_first_page_and_listed() {
		let _turn = turn();
		let pool = sqlx::sqlite::SqlitePoolOptions::new()
			.max_connections(1)
			.connect("sqlite::memory:")
			.await
			.unwrap();
		crate::loop_v1::memory::MIGRATOR.run(&pool).await.unwrap();
		install_for_tests(std::sync::Arc::new(Store::on(pool.clone(), "/work/app")));

		let pdf: &'static [u8] = Box::leak(datasheet().into_boxed_slice());
		let html: &'static [u8] = b"<html><body>A product page, not a PDF.</body></html>";
		let maker = bytes(vec![
			("/guide.pdf", 404, "application/pdf", b"gone".as_slice()),
			("/ds/tps62840.pdf", 200, "application/pdf", pdf),
			("/page.html", 200, "text/html", html),
		]);
		let results = format!(
			r#"<div class="result"><a class="result__a" href="{maker}/guide.pdf">TPS6284x user's guide</a></div>
<div class="result"><a class="result__a" href="{maker}/ds/tps62840.pdf">TPS62840 datasheet</a></div>
<div class="result"><a class="result__a" href="{maker}/page.html">TPS62840 product page</a></div>
<div class="result"><a class="result__a" href="https://www.mouser.com/datasheet/2/405/tps62840.pdf">Mouser's copy</a></div>"#
		);
		let endpoints = sources(results);
		// The address that names the part is read first, so the missing one is never asked.
		let out =
			datasheet_lookup_in(&args(" tps62840dlcr ", None), &endpoints, &Keys::default())
				.await
				.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.starts_with("datasheet_lookup: TPS62840DLCR · asked "),
			"{out}"
		);
		assert!(
			out.contains("[S1] tps62840.pdf · fetched ")
				&& out.contains(
					" · a PDF of 1 page(s), kept a page at a time; source_open(1, n) reads page n of \
				 it · cite it as [S1]\n"
				),
			"{out}"
		);
		assert!(
			out.contains(&format!(
				"page 1 of 1 page(s), as 127.0.0.1 served it, at {maker}/ds/tps62840.pdf; a figure's labels \
				 come in whatever order the PDF wrote them:\n"
			)) && out.contains("TPS62840 1.8-V to 6.5-V, 750-mA step-down converter"),
			"{out}"
		);
		// Every hit but the one read is listed: the copies that name the part before the rest.
		let listed = out
			.split("the search's other hits:\n")
			.nth(1)
			.expect("the list");
		assert!(
			listed.starts_with(&format!(
				"  Mouser's copy — https://www.mouser.com/datasheet/2/405/tps62840.pdf\n  \
				 TPS6284x user's guide — {maker}/guide.pdf\n  TPS62840 product page — {maker}/page.html\n"
			)),
			"{out}"
		);
		reset_for_tests();
	}

	#[tokio::test]
	async fn a_failed_address_is_named_and_the_next_one_is_read() {
		let _turn = turn();
		let pdf: &'static [u8] = Box::leak(datasheet().into_boxed_slice());
		let maker = bytes(vec![
			(
				"/first.pdf",
				403,
				"text/html",
				b"<html>no</html>".as_slice(),
			),
			("/second.pdf", 200, "application/pdf", pdf),
		]);
		let results = format!(
			r#"<div class="result"><a class="result__a" href="{maker}/first.pdf">One</a></div>
<div class="result"><a class="result__a" href="{maker}/second.pdf">Two</a></div>"#
		);
		let endpoints = sources(results);
		let out = datasheet_lookup_in(&args("LM358", None), &endpoints, &Keys::default())
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.contains(&format!(
				"page 1 of 1 page(s), as 127.0.0.1 served it, at {maker}/second.pdf; a figure's labels come \
				 in whatever order the PDF wrote them:\n"
			)),
			"{out}"
		);
		assert!(
			out.contains(&format!(
				"not read before it: {maker}/first.pdf: answered 403\n"
			)),
			"{out}"
		);
	}

	#[tokio::test]
	async fn what_is_not_found_is_said_and_nothing_is_guessed() {
		let _turn = turn();
		let maker = bytes(vec![]);
		let results = format!(
			r#"<div class="result"><a class="result__a" href="{maker}/page.html">A page</a></div>"#
		);
		let endpoints = sources(results);
		let out = datasheet_lookup_in(&args("ZZZ9999", None), &endpoints, &Keys::default())
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.contains("no datasheet was read for ZZZ9999: the search found no PDF\n")
				&& out.contains("the search's other hits:\n  A page — "),
			"{out}"
		);
		let results = format!(
			r#"<div class="result"><a class="result__a" href="{maker}/none.pdf">A gone PDF</a></div>"#
		);
		let endpoints = sources(results);
		let out = datasheet_lookup_in(&args("ZZZ9999", None), &endpoints, &Keys::default())
			.await
			.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			out.contains(&format!(
				"no datasheet was read for ZZZ9999: {maker}/none.pdf: answered 404\n"
			)),
			"{out}"
		);
		let said = datasheet_lookup_in(&args("x", None), &endpoints, &Keys::default())
			.await
			.expect_err("too short");
		assert!(
			said.to_string()
				.contains("a part number is 2..=48 letters and digits"),
			"{said}"
		);
		let said =
			datasheet_lookup_in(&args("LM358 OR 1=1", None), &endpoints, &Keys::default())
				.await
				.expect_err("not a part number");
		assert!(said.to_string().contains("not \"LM358 OR 1=1\""), "{said}");
	}

	#[tokio::test]
	async fn a_maker_by_its_domain_narrows_the_search_and_by_its_name_widens_the_words() {
		let _turn = turn();
		let (base, seen) = standin::serve(vec![standin::route(
			"/html",
			200,
			"text/html; charset=utf-8",
			"<html><body>nothing</body></html>",
		)]);
		let endpoints = Endpoints {
			duckduckgo: format!("{base}/html"),
			..Endpoints::live()
		};
		let _ =
			datasheet_lookup_in(&args("LM358", Some("ti.com")), &endpoints, &Keys::default())
				.await
				.expect("an answer, though it holds nothing");
		let _ = datasheet_lookup_in(
			&args("LM358", Some("Texas Instruments")),
			&endpoints,
			&Keys::default(),
		)
		.await
		.expect("an answer, though it holds nothing");
		let seen = seen.lock().unwrap();
		let asked: Vec<&str> = seen.iter().map(String::as_str).collect();
		assert!(
			asked.iter().any(|line| line.contains("site%3Ati.com")),
			"{seen:?}"
		);
		assert!(
			asked
				.iter()
				.any(|line| line.contains("LM358+Texas+Instruments+datasheet")),
			"{seen:?}"
		);
		assert!(
			!asked.iter().any(|line| line.contains("site%3ATexas")),
			"{seen:?}"
		);
	}

	#[test]
	fn the_part_is_named_before_the_rest() {
		assert_eq!(
			query("LM358", Some("ti.com")),
			("LM358 datasheet filetype:pdf".to_string(), Some("ti.com"))
		);
		assert_eq!(
			query("LM358", Some("Texas Instruments")).0,
			"LM358 Texas Instruments datasheet filetype:pdf"
		);
		assert_eq!(query("LM358", None).1, None);
		assert!(is_pdf("https://a.test/x.pdf") && is_pdf("https://a.test/x.PDF?x=1"));
		assert!(!is_pdf("https://a.test/x.pdf.html"));
		assert_eq!(
			stems("TPS62840DLCR"),
			["TPS62840DL", "TPS62840D", "TPS62840", "TPS62840DLCR"]
		);
		assert_eq!(stems("AB12"), ["AB12"]);
		assert!(names_part(
			"https://www.ti.com/lit/ds/symlink/tps62840.pdf",
			"TPS62840DLCR"
		));
		assert!(!names_part(
			"https://www.ti.com/lit/pdf/sbvu067",
			"TPS62840DLCR"
		));
		let (pdfs, others) = ranked(
			vec![
				hit("https://a.test/guide.pdf", "guide"),
				hit("https://a.test/page.html", "page"),
				hit("https://a.test/lm358.pdf", "the part"),
			],
			"LM358DR",
		);
		let urls: Vec<&str> = pdfs.iter().map(|hit| hit.url.as_str()).collect();
		assert_eq!(
			urls,
			["https://a.test/lm358.pdf", "https://a.test/guide.pdf"]
		);
		assert_eq!(others.len(), 1);
	}

	#[ignore = "makes real network requests"]
	#[tokio::test]
	async fn live_datasheet_lookup() {
		for (part, maker) in [
			("TPS62840DLCR", None),
			("TCPP01-M12", None),
			("AD8232", None),
		] {
			let started = std::time::Instant::now();
			let out = datasheet_lookup_in(&args(part, maker), &Endpoints::live(), &keys())
				.await
				.unwrap_or_else(|error| format!("(not answered) {error}"));
			eprintln!("--- {part}, {:?}\n{out}", started.elapsed());
		}
	}
}
