//! `sanctions_check`: whether a name is on the OFAC SDN list or on the UN's consolidated list.
//!
//! It answers match, possible match or no match, and never that a name is cleared. Each list is
//! kept for a day under the cache, so a check does not download it each time. The answer says
//! which lists it read, as of which day, and which lists it did not.
//!
//! One concern a file, under this one: `names`, how a name is folded and compared, and `lists`,
//! the two lists as they are read, with the tool and the day's copies here.

use std::{path::Path, time::Duration};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::kept::{Kept, Spec, cache_dir};
use crate::loop_v1::memory::now;

mod lists;
mod names;

#[cfg(test)]
mod tests;

use lists::{Hit, List, sdn, un};
use names::Folded;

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
/// Both lists, kept for a day under the cache and parsed once for this process.
static LISTS: Kept<List> = Kept::new();

/// How a list is read: a large file that may take its time.
const READ: Spec = Spec {
	patience: PATIENCE,
	max: MAX_LIST_BYTES,
	accept: "application/xml, text/xml, */*;q=0.5",
};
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
	let dir = dir.map_or_else(|| cache_dir("sanctions"), Path::to_path_buf);
	let (ofac, ofac_stale) = LISTS
		.get(&endpoints.sdn, &dir.join("sdn.xml"), READ, sdn)
		.await?;
	let (un, un_stale) = LISTS
		.get(&endpoints.un, &dir.join("un.xml"), READ, un)
		.await?;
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
