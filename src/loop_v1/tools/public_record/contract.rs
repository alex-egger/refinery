//! `contract_lookup`: USAspending's federal contract awards, by recipient, awarding agency or
//! NAICS code, largest first.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Endpoints, day, json_of, limit_of, post};
use crate::loop_v1::memory::now;
use crate::loop_v1::tools::{http, osint::cut};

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

impl Tool for ContractLookup {
	const NAME: &'static str = "contract_lookup";
	type Error = ToolExecutionError;
	type Args = ContractLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"US federal contract awards from USAspending: by recipient, awarding agency or NAICS code, in a fiscal year or the last 365 days, largest first. Contracts and orders only. Awards are as agencies reported them, and the window is by action date.".to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"recipient":{"type":"string","description":"A recipient's name as USAspending has it; part of it is enough"},
			"agency":{"type":"string","description":"An awarding agency by its name at either tier, as USAspending writes it, such as Department of the Navy"},
			"naics":{"type":"string","description":"A NAICS code, two to six digits, such as 336411"},
			"year":{"type":"integer","description":"A federal fiscal year from 2008 on, 2026 for October 2025 to September 2026; the last 365 days when omitted"},
			"limit":{"type":"integer","description":"How many awards, largest first: 1 to 50, 10 by default"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		contract_lookup_in(&args, &Endpoints::live(), &day(0)).await
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::tools::http::standin;

	const AWARDS: &str = r#"{"spending_level":"awards","limit":10,"results":[
{"internal_id":309494502,"Award ID":"N0001917C0001","Recipient Name":"LOCKHEED MARTIN CORPORATION","Award Amount":35135514910.2,"Description":"LRIP LOT 12 ADVANCE ACQUISITION CONTRACT","Start Date":"2017-11-17","End Date":"2031-03-31","Awarding Agency":"Department of Defense","Awarding Sub Agency":"Defense Contract Management Agency","NAICS":{"code":"336411","description":"AIRCRAFT MANUFACTURING"},"generated_internal_id":"CONT_AWD_N0001917C0001_9700_-NONE_"},
{"internal_id":368379430,"Award ID":"W912NW26PA034","Recipient Name":"SIKORSKY AIRCRAFT CORPORATION","Award Amount":1762.62,"Description":null,"Start Date":null,"End Date":null,"Awarding Agency":"Department of Defense","Awarding Sub Agency":"Department of the Army","NAICS":null,"generated_internal_id":"CONT_AWD_W912NW26PA034_9700_-NONE_"}
],"page_metadata":{"page":1,"hasNext":true,"last_record_unique_id":368379430}}"#;

	#[tokio::test]
	async fn an_award_search_sends_what_usaspending_takes_and_reads_what_it_gives() {
		let (base, seen) = standin::serve(vec![standin::route(
			"/awards",
			200,
			"application/json",
			AWARDS,
		)]);
		let endpoints = Endpoints {
			usaspending: format!("{base}/awards"),
			..Endpoints::live()
		};
		let args = ContractLookupArgs {
			recipient: Some("Lockheed Martin".to_string()),
			agency: None,
			naics: Some("336411".to_string()),
			year: Some(2026),
			limit: Some(10),
		};
		let found = contract_lookup_in(&args, &endpoints, "2026-12-05")
			.await
			.unwrap();
		for said in [
			"contract_lookup: recipient \"Lockheed Martin\" · NAICS \"336411\" · fiscal year 2026 · USAspending · asked ",
			"1. N0001917C0001 · LOCKHEED MARTIN CORPORATION · $35,135,514,910 · 2017-11-17 → 2031-03-31\n",
			"   Department of Defense, Defense Contract Management Agency · NAICS 336411 AIRCRAFT MANUFACTURING · LRIP LOT 12 ADVANCE ACQUISITION CONTRACT · https://www.usaspending.gov/award/CONT_AWD_N0001917C0001_9700_-NONE_\n",
			"2. W912NW26PA034 · SIKORSKY AIRCRAFT CORPORATION · $1,763\n   Department of Defense, Department of the Army · https://www.usaspending.gov/award/CONT_AWD_W912NW26PA034_9700_-NONE_\n",
			"2 award(s), largest first, and there are more · contracts and orders only",
			"the window 2025-10-01 to 2026-09-30 is by action date · a description is what the agency typed\n",
		] {
			assert!(found.contains(said), "missing {said:?} in\n{found}");
		}
		let asked = seen.lock().unwrap().clone();
		assert_eq!(asked.len(), 1);
		assert!(
			asked[0].starts_with("POST /awards HTTP/1.1 | "),
			"{asked:?}"
		);
		for sent in [
			"\"recipient_search_text\":[\"Lockheed Martin\"]",
			"\"naics_codes\":[\"336411\"]",
			"\"award_type_codes\":[\"A\",\"B\",\"C\",\"D\"]",
			"\"start_date\":\"2025-10-01\"",
			"\"sort\":\"Award Amount\"",
			"\"order\":\"desc\"",
		] {
			assert!(asked[0].contains(sent), "not sent: {sent} in {asked:?}");
		}
	}

	#[tokio::test]
	async fn an_agency_is_asked_at_both_tiers_and_a_refusal_is_passed_on() {
		let (base, seen) = standin::serve(vec![
			standin::route("/awards", 200, "application/json", AWARDS),
			standin::route(
				"/awards-bad",
				422,
				"application/json",
				r#"{"detail":"Missing value: 'filters' is a required field"}"#,
			),
		]);
		let args = ContractLookupArgs {
			recipient: None,
			agency: Some("Department of the Navy".to_string()),
			naics: None,
			year: None,
			limit: None,
		};
		contract_lookup_in(
			&args,
			&Endpoints {
				usaspending: format!("{base}/awards"),
				..Endpoints::live()
			},
			"2026-12-05",
		)
		.await
		.unwrap();
		let asked = seen.lock().unwrap().clone();
		for sent in [
			"\"tier\":\"toptier\"",
			"\"tier\":\"subtier\"",
			"\"name\":\"Department of the Navy\"",
			"\"type\":\"awarding\"",
		] {
			assert!(asked[0].contains(sent), "not sent: {sent} in {asked:?}");
		}
		assert!(
			!asked[0].contains("recipient_search_text"),
			"no recipient was asked: {asked:?}"
		);

		let refused = contract_lookup_in(
			&args,
			&Endpoints {
				usaspending: format!("{base}/awards-bad"),
				..Endpoints::live()
			},
			"2026-12-05",
		)
		.await;
		let refused = refused.expect_err("a 422 is not an answer").to_string();
		assert!(refused.contains("answered 422"), "{refused}");
		assert!(refused.contains("Missing value"), "{refused}");
	}

	#[tokio::test]
	async fn a_bad_ask_is_refused_before_anything_is_sent() {
		let (base, seen) = standin::serve(vec![standin::route(
			"/awards",
			200,
			"application/json",
			AWARDS,
		)]);
		let endpoints = Endpoints {
			usaspending: format!("{base}/awards"),
			..Endpoints::live()
		};
		for (naics, year, limit, wrong) in [
			(Some("X".to_string()), None, None, "two to six digits"),
			(None, Some(2000), None, "from 2008"),
			(None, None, Some(0), "limit must be 1..=50"),
			(None, Some(2030), None, "from 2008"),
		] {
			let args = ContractLookupArgs {
				recipient: None,
				agency: None,
				naics,
				year,
				limit,
			};
			let refused = contract_lookup_in(&args, &endpoints, "2026-12-05")
				.await
				.expect_err("refused");
			assert!(refused.to_string().contains(wrong), "{refused}");
		}
		assert!(seen.lock().unwrap().is_empty(), "nothing was asked");
	}

	#[test]
	fn a_window_is_a_fiscal_year_cut_at_today_and_the_default_is_the_last_365_days() {
		assert_eq!(
			window(Some(2026), "2026-12-05"),
			Ok(("2025-10-01".to_string(), "2026-09-30".to_string()))
		);
		assert_eq!(
			window(Some(2027), "2026-12-05"),
			Ok(("2026-10-01".to_string(), "2026-12-05".to_string()))
		);
		assert_eq!(window(Some(2008), "2026-12-05").unwrap().0, "2007-10-01");
		assert!(window(Some(2007), "2026-12-05").is_err());
		let (start, end) = window(None, "2026-12-05").unwrap();
		assert_eq!(end, "2026-12-05");
		assert!(start < end && start.starts_with("20"), "{start}");
	}

	#[test]
	fn an_amount_is_dollars_grouped_without_cents() {
		assert_eq!(money(&json!(35135514910.2)), "$35,135,514,910");
		assert_eq!(money(&json!(1762.62)), "$1,763");
		assert_eq!(money(&json!(0)), "$0");
		assert_eq!(money(&json!(-1234.5)), "-$1,235");
		assert_eq!(money(&json!(999)), "$999");
		assert_eq!(money(&Value::Null), "no amount");
		assert_eq!(money(&json!("12")), "no amount");
	}
}
