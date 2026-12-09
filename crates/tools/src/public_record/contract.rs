//! `contract_lookup`: USAspending's federal contract awards, by recipient, awarding agency or
//! NAICS code, largest first.

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Endpoints, day, json_of, limit_of, post};
use crate::{http, osint::cut};
use refinery_memory::now;

#[derive(Debug, Clone, Deserialize)]
pub struct ContractLookupArgs {
	/// A recipient's name as USAspending has it. Part of the name is enough.
	pub recipient: Option<String>,
	/// An awarding agency by its name at either tier, as USAspending writes it:
	/// `Department of Defense` or `Department of the Navy`.
	pub agency: Option<String>,
	/// A NAICS code, two to six digits.
	pub naics: Option<String>,
	/// A federal fiscal year, 2008 or later. The default is the last 365 days.
	pub year: Option<u16>,
	/// How many awards, largest first: 1 to 50, 10 by default.
	pub limit: Option<usize>,
}

/// The window asked of USAspending: a fiscal year, or the last 365 days. A fiscal year that has
/// not ended is cut at today.
fn window(year: Option<u16>, today: &str) -> Result<(String, String), String> {
	let Some(year) = year else {
		return Ok((day(365), today.to_string()));
	};
	if year < 2008 || format!("{}-10-01", year - 1).as_str() > today {
		return Err(format!(
			"year must be a fiscal year from 2008 to this one, not {year}"
		));
	}
	let start = format!("{}-10-01", year - 1);
	let end = format!("{year}-09-30");
	Ok((start, end.min(today.to_string())))
}

/// A dollar amount as a reader wants it: dollars, grouped, no cents.
fn money(amount: &Value) -> String {
	let Some(amount) = amount.as_f64() else {
		return "no amount".to_string();
	};
	let digits = amount.abs().round() as i128;
	let sign = if amount < 0.0 { "-" } else { "" };
	let digits = digits.abs().to_string();
	let mut grouped = String::new();
	for (at, digit) in digits.chars().enumerate() {
		if at > 0 && (digits.len() - at).is_multiple_of(3) {
			grouped.push(',');
		}
		grouped.push(digit);
	}
	format!("{sign}${grouped}")
}

pub(super) fn field(value: &Value, name: &str) -> String {
	value[name].as_str().unwrap_or_default().trim().to_string()
}

pub async fn contract_lookup_in(
	args: &ContractLookupArgs,
	endpoints: &Endpoints,
	today: &str,
) -> Result<String, ToolExecutionError> {
	let recipient = args.recipient.as_deref().map(str::trim).unwrap_or_default();
	let agency = args.agency.as_deref().map(str::trim).unwrap_or_default();
	let naics = args.naics.as_deref().map(str::trim).unwrap_or_default();
	if !naics.is_empty()
		&& (!(2..=6).contains(&naics.len()) || !naics.chars().all(|c| c.is_ascii_digit()))
	{
		return Err(ToolExecutionError::other(format!(
			"naics must be a code of two to six digits, not {naics:?}"
		)));
	}
	let (start, end) = window(args.year, today).map_err(ToolExecutionError::other)?;
	let limit = limit_of(args.limit)?;

	let mut filters = json!({
		// Contracts, orders and their definitive contracts: assistance is not this tool's.
		"award_type_codes": ["A", "B", "C", "D"],
		"time_period": [{"start_date": start, "end_date": end}],
	});
	if !recipient.is_empty() {
		filters["recipient_search_text"] = json!([recipient]);
	}
	if !agency.is_empty() {
		// An agency is a top tier for some awards and under one for others: both are asked.
		filters["agencies"] = json!([
			{"type": "awarding", "tier": "toptier", "name": agency},
			{"type": "awarding", "tier": "subtier", "name": agency},
		]);
	}
	if !naics.is_empty() {
		filters["naics_codes"] = json!([naics]);
	}
	let body = json!({
		"filters": filters,
		"fields": [
			"Award ID", "Recipient Name", "Award Amount", "Description",
			"Start Date", "End Date", "Awarding Agency", "Awarding Sub Agency", "NAICS",
		],
		"limit": limit,
		"page": 1,
		// Largest first. A sort must be among the fields asked for.
		"sort": "Award Amount",
		"order": "desc",
	});
	let answer = post(&endpoints.usaspending, &body).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let found = json_of(&answer)?;
	let results = found["results"].as_array().cloned().unwrap_or_default();
	let mut more = found["page_metadata"]["hasNext"] == Value::Bool(true);

	let mut asked = Vec::new();
	for (what, value) in [
		("recipient", recipient),
		("agency", agency),
		("NAICS", naics),
	] {
		if !value.is_empty() {
			asked.push(format!("{what} {value:?}"));
		}
	}
	asked.push(if args.year.is_some() {
		format!("fiscal year {}", args.year.unwrap_or_default())
	} else {
		"the last 365 days".to_string()
	});
	let mut out = format!(
		"contract_lookup: {} · USAspending · asked {}\n",
		asked.join(" · "),
		now()
	);
	for (at, award) in results.iter().enumerate() {
		let naics = &award["NAICS"];
		let naics = if naics.is_object() {
			format!(
				" · NAICS {} {}",
				field(naics, "code"),
				field(naics, "description")
			)
		} else {
			String::new()
		};
		let dates = [field(award, "Start Date"), field(award, "End Date")];
		let dates = if dates.iter().any(|date| !date.is_empty()) {
			format!(" · {} → {}", dates[0], dates[1])
		} else {
			String::new()
		};
		let description = field(award, "Description");
		let description = if description.is_empty() {
			String::new()
		} else {
			format!(" · {}", cut(&description, 160))
		};
		let page = field(award, "generated_internal_id");
		out.push_str(&format!(
			"{}. {} · {} · {}{}\n   {}{}{}{}\n",
			at + 1,
			field(award, "Award ID"),
			field(award, "Recipient Name"),
			money(&award["Award Amount"]),
			dates,
			[
				field(award, "Awarding Agency"),
				field(award, "Awarding Sub Agency")
			]
			.iter()
			.filter(|part| !part.is_empty())
			.cloned()
			.collect::<Vec<_>>()
			.join(", "),
			naics,
			description,
			if page.is_empty() {
				String::new()
			} else {
				format!(" · https://www.usaspending.gov/award/{page}")
			},
		));
	}
	if results.is_empty() {
		out.push_str("no award in the window\n");
	}
	more &= !results.is_empty();
	out.push_str(&format!(
		"{} award(s), largest first{} · contracts and orders only, award types A to D: grants and other assistance are not in this answer · the window {} to {} is by action date{} · a description is what the agency typed\n",
		results.len(),
		if more { ", and there are more" } else { "" },
		start,
		end,
		if args.year.is_some() && end != format!("{}-09-30", args.year.unwrap_or_default()) {
			", cut at today because the fiscal year has not ended"
		} else {
			""
		},
	));
	out.push_str("when an award has no page above, its Award ID can be searched at https://www.usaspending.gov\n");
	Ok(out)
}

pub struct ContractLookup;

tool_impl! {
	ContractLookup {
		name: "contract_lookup",
		args: ContractLookupArgs,
		description: "US federal contract awards from USAspending: by recipient, awarding agency or NAICS code, in a fiscal year or the last 365 days, largest first. Contracts and orders only. Awards are as agencies reported them, and the window is by action date.",
		parameters: json!({"type":"object","properties":{
					"recipient":{"type":"string","description":"A recipient's name as USAspending has it; part of it is enough"},
					"agency":{"type":"string","description":"An awarding agency by its name at either tier, as USAspending writes it, such as Department of the Navy"},
					"naics":{"type":"string","description":"A NAICS code, two to six digits, such as 336411"},
					"year":{"type":"integer","description":"A federal fiscal year from 2008 on, 2026 for October 2025 to September 2026; the last 365 days when omitted"},
					"limit":{"type":"integer","description":"How many awards, largest first: 1 to 50, 10 by default"}
				}}),
		call: args => contract_lookup_in(&args, &Endpoints::live(), &day(0)).await,
	}
}

#[cfg(test)]
mod tests;
