//! `opportunity`: what is asked of SAM.gov for the opportunities, and an answer's records
//! as lines.

use rig::tool::ToolExecutionError;
use serde_json::Value;

use super::{PAGE, Request, SamLookupArgs, counted, iso_day, money, other, slash_day, words};

pub(super) fn opportunity(
	args: &SamLookupArgs,
	title: &str,
	limit: usize,
	now: i64,
) -> Result<Request, ToolExecutionError> {
	let psc = args
		.psc
		.as_deref()
		.unwrap_or_default()
		.trim()
		.to_ascii_uppercase();
	if !psc.is_empty()
		&& (!(1..=4).contains(&psc.len())
			|| !psc
				.bytes()
				.all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit()))
	{
		return Err(other(format!(
			"psc is a code of one to four letters and digits, as J015, not {psc:?}"
		)));
	}
	let state = args
		.state
		.as_deref()
		.unwrap_or_default()
		.trim()
		.to_ascii_uppercase();
	if !state.is_empty()
		&& (state.len() != 2 || !state.bytes().all(|byte| byte.is_ascii_uppercase()))
	{
		return Err(other(format!(
			"state is a state's two letters, as MO, not {state:?}"
		)));
	}
	let naics = args.naics.as_deref().unwrap_or_default().trim().to_string();
	if !naics.is_empty()
		&& (!(2..=6).contains(&naics.len())
			|| !naics.bytes().all(|byte| byte.is_ascii_digit()))
	{
		return Err(other(format!(
			"naics is a code of two to six digits, not {naics:?}"
		)));
	}
	let kinds: Vec<String> = args
		.notice_type
		.as_deref()
		.unwrap_or_default()
		.split(',')
		.map(|kind| kind.trim().to_ascii_lowercase())
		.filter(|kind| !kind.is_empty())
		.collect();
	for kind in &kinds {
		if !matches!(
			kind.as_str(),
			"k" | "o" | "p" | "s" | "r" | "a" | "u" | "g" | "i"
		) {
			return Err(other(format!(
				"notice_type is letters from k, o, p, s, r, a, u, g and i, as k,o, not {kind:?}"
			)));
		}
	}
	let days = args.days.unwrap_or(30);
	if !(1..=366).contains(&days) {
		return Err(other(format!("days is 1..=366, not {days}")));
	}
	if title.is_empty()
		&& naics.is_empty()
		&& psc.is_empty()
		&& state.is_empty()
		&& kinds.is_empty()
	{
		return Err(other(
			"an opportunity search needs a word of the title (query), a naics, a psc, a state \
			 or a notice_type"
				.to_string(),
		));
	}
	let mut query: Vec<(&'static str, String)> = vec![
		("limit", PAGE.to_string()),
		(
			"postedFrom",
			slash_day(now.saturating_sub(i64::from(days) * 86_400)),
		),
		("postedTo", slash_day(now)),
	];
	let mut described: Vec<String> = Vec::new();
	if !title.is_empty() {
		query.push(("title", title.to_string()));
		described.push(format!("whose title holds {title:?}"));
	}
	if !naics.is_empty() {
		query.push(("ncode", naics.clone()));
		described.push(format!("NAICS {naics}"));
	}
	if !psc.is_empty() {
		query.push(("ccode", psc.clone()));
		described.push(format!("PSC {psc}"));
	}
	if !state.is_empty() {
		query.push(("state", state.clone()));
		described.push(format!("performed in {state}"));
	}
	if !kinds.is_empty() {
		query.push(("ptype", kinds.join(",")));
		described.push(format!("notice kind {}", kinds.join(",")));
	}
	Ok(Request {
		path: "/opportunities/v2/search",
		query,
		limit,
		said: format!(
			"opportunities {}, posted in the last {days} days",
			described.join(", ")
		),
		title: format!("SAM.gov opportunities, the last {days} days"),
	})
}

pub(super) fn opportunities(found: &Value, limit: usize) -> String {
	let total = found["totalRecords"].as_u64().unwrap_or(0);
	let mut rows: Vec<Value> = found["opportunitiesData"]
		.as_array()
		.cloned()
		.unwrap_or_default();
	rows.sort_by_key(|a| std::cmp::Reverse(words(a, "postedDate")));
	let sent = rows.len();
	let mut out = if u64::try_from(sent).unwrap_or(u64::MAX) >= total {
		format!(
			"{}, newest posted first\n",
			counted(total, "opportunity", "opportunities")
		)
	} else {
		format!(
			"{} answered for; the newest {} of the first {sent} SAM.gov sent\n",
			counted(total, "opportunity", "opportunities"),
			rows.len().min(limit)
		)
	};
	for (index, row) in rows.iter().take(limit).enumerate() {
		let mut parts = vec![
			format!("{}. {}", index + 1, words(row, "title")),
			words(row, "type"),
		];
		let office: Vec<String> = ["department", "subTier", "office"]
			.into_iter()
			.map(|key| words(row, key))
			.filter(|part| !part.is_empty())
			.collect();
		parts.push(office.join(" / "));
		parts.push(format!("posted {}", words(row, "postedDate")));
		if !words(row, "responseDeadLine").is_empty() {
			parts.push(format!("closes {}", words(row, "responseDeadLine")));
		}
		if !words(row, "naicsCode").is_empty() {
			parts.push(format!("NAICS {}", words(row, "naicsCode")));
		}
		if !words(row, "classificationCode").is_empty() {
			parts.push(format!("PSC {}", words(row, "classificationCode")));
		}
		if !words(row, "typeOfSetAsideDescription").is_empty() {
			parts.push(words(row, "typeOfSetAsideDescription"));
		}
		let place = &row["placeOfPerformance"];
		let city = words(&place["city"], "name");
		let state_code = words(&place["state"], "code");
		if !city.is_empty() || !state_code.is_empty() {
			parts.push(format!("performed in {city}, {state_code}"));
		}
		let award = &row["award"];
		if !words(award, "number").is_empty() {
			parts.push(format!(
				"awarded to {} for {} on {}",
				words(&award["awardee"], "name"),
				money(&words(award, "amount")),
				iso_day(&words(award, "date"))
			));
		}
		if words(row, "active") == "No" {
			parts.push(format!("archived {}", words(row, "archiveDate")));
		}
		parts.push(format!(
			"https://sam.gov/opp/{}/view",
			words(row, "noticeId")
		));
		out.push_str(&parts.join(" · "));
		out.push('\n');
	}
	out.push_str(
		"each notice's full text is on its page at sam.gov, to be read there with web_fetch; \
		 SAM.gov's own link to a description needs the key, so it is not given here\n",
	);
	out
}

#[cfg(test)]
#[allow(
	clippy::await_holding_lock,
	reason = "every test takes its turn with the one installed file"
)]
mod tests;
