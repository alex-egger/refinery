//! The indicators: what one indicator of one country answered for the years asked, the codes to
//! ask for, and how a value is shown in the table.

use std::{
	collections::HashMap,
	time::{SystemTime, UNIX_EPOCH},
};

use rig::tool::ToolExecutionError;
use serde_json::Value;

use super::countries::ask;
use super::{Endpoints, FIRST_YEAR, MAX_INDICATORS};
use crate::{dates, http};

/// The indicators asked for when none are named: people, output, prices, work, trade and the
/// military.
pub(super) const DEFAULT: [&str; 10] = [
	"SP.POP.TOTL",
	"NY.GDP.MKTP.CD",
	"NY.GDP.PCAP.CD",
	"NY.GDP.MKTP.PP.CD",
	"NY.GDP.MKTP.KD.ZG",
	"FP.CPI.TOTL.ZG",
	"SL.UEM.TOTL.ZS",
	"NE.TRD.GNFS.ZS",
	"MS.MIL.XPND.CD",
	"MS.MIL.XPND.GD.ZS",
];
/// What one indicator answered.
pub(super) struct Read {
	/// Its code, as it was asked for.
	pub(super) code: String,
	/// Its name as the World Bank gives it. `None` when it knows no such indicator.
	pub(super) name: Option<String>,
	/// When the World Bank last updated the series, as it says.
	pub(super) updated: String,
	/// Each year asked for, with its value. A year with none has none.
	pub(super) years: Vec<(u16, Option<f64>)>,
}

/// A number as the answer gives it: `Some(None)` for a year with no value.
fn number(value: &Value) -> Option<Option<f64>> {
	match value {
		Value::Null => Some(None),
		Value::Number(number) => number.as_f64().filter(|value| value.is_finite()).map(Some),
		_ => None,
	}
}

/// One indicator of one country, for the years asked.
pub(super) fn read<'a>(
	endpoints: &'a Endpoints,
	id: &'a str,
	code: &'a str,
	from: u16,
	to: u16,
) -> refinery_base::BoxedFuture<'a, Result<Read, ToolExecutionError>> {
	std::boxed::Box::pin(read_chain(endpoints, id, code, from, to))
}

async fn read_chain(
	endpoints: &Endpoints,
	id: &str,
	code: &str,
	from: u16,
	to: u16,
) -> Result<Read, ToolExecutionError> {
	let url = ask(
		&endpoints.api,
		&format!("/country/{id}/indicator/{code}"),
		&[
			("format", "json"),
			("date", &format!("{from}:{to}")),
			("per_page", "100"),
		],
	)?;
	let answer = http::get(&url, "application/json", &[]).await?;
	if !answer.ok() {
		return Err(http::refused(&answer));
	}
	let value: Value = serde_json::from_slice(&answer.body).map_err(|_| {
		ToolExecutionError::other("the World Bank did not answer JSON as it was asked")
	})?;
	// Each year asked for, with nothing in it until the answer gives a value.
	let blank = || (from..=to).map(|year| (year, None)).collect();
	let Some(answer) = value.as_array() else {
		return Err(ToolExecutionError::other(
			"the World Bank's answer was not a list",
		));
	};
	if answer.len() < 2 {
		// Its word for an indicator it does not know, said with a success status.
		return Ok(Read {
			code: code.to_string(),
			name: None,
			updated: String::new(),
			years: blank(),
		});
	}
	let name = answer[1]
		.as_array()
		.and_then(|rows| rows.first())
		.and_then(|row| row["indicator"]["value"].as_str())
		.unwrap_or(code)
		.to_string();
	let updated = answer[0]["lastupdated"].as_str().unwrap_or("").to_string();
	let mut values: HashMap<u16, Option<f64>> = HashMap::new();
	for row in answer[1].as_array().into_iter().flatten() {
		if let (Some(year), Some(value)) = (
			row["date"]
				.as_str()
				.and_then(|date| date.parse::<u16>().ok()),
			number(&row["value"]),
		) {
			values.insert(year, value);
		}
	}
	let years = (from..=to)
		.map(|year| {
			// A year the answer does not name has no value.
			(year, values.get(&year).copied().flatten())
		})
		.collect();
	Ok(Read {
		code: code.to_string(),
		name: Some(name),
		updated,
		years,
	})
}

/// The indicators to ask for, as codes, each once, in the order asked. The default set when none
/// are named.
pub(super) fn indicators(
	asked: &Option<Vec<String>>,
) -> Result<Vec<String>, ToolExecutionError> {
	let Some(codes) = asked.as_ref().filter(|codes| !codes.is_empty()) else {
		return Ok(DEFAULT.iter().map(|code| code.to_string()).collect());
	};
	if codes.len() > MAX_INDICATORS {
		return Err(ToolExecutionError::other(format!(
			"ask for at most {MAX_INDICATORS} indicators at a time, not {}",
			codes.len()
		)));
	}
	let mut once: Vec<String> = Vec::new();
	for code in codes {
		let code = code.trim().to_ascii_uppercase();
		if !(3..=32).contains(&code.len())
			|| !code
				.chars()
				.all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '.')
		{
			return Err(ToolExecutionError::other(format!(
				"an indicator is a World Bank code, such as NY.GDP.MKTP.CD, not {:?}",
				code
			)));
		}
		if !once.contains(&code) {
			once.push(code);
		}
	}
	Ok(once)
}

/// This year, from the clock.
pub(super) fn this_year() -> u16 {
	let secs = SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map(|passed| passed.as_secs())
		.unwrap_or(0);
	dates::stamp(secs as i64)
		.get(..4)
		.and_then(|year| year.parse().ok())
		.unwrap_or(FIRST_YEAR)
}

/// With a comma every three digits before the point.
pub(super) fn grouped(value: f64, digits: usize) -> String {
	let text = format!("{value:.digits$}");
	let (whole, rest) = text
		.split_once('.')
		.map_or((text.as_str(), None), |(whole, rest)| (whole, Some(rest)));
	let (sign, digits) = whole
		.strip_prefix('-')
		.map_or(("", whole), |digits| ("-", digits));
	let mut grouped = String::new();
	for (at, ch) in digits.chars().enumerate() {
		if at > 0 && (digits.len() - at).is_multiple_of(3) {
			grouped.push(',');
		}
		grouped.push(ch);
	}
	match rest {
		Some(rest) => format!("{sign}{grouped}.{rest}"),
		None => format!("{sign}{grouped}"),
	}
}

/// A value as the table shows it: a percent with one decimal, a large number in millions or
/// billions, the rest as it is.
pub(super) fn scaled(value: f64, name: &str) -> String {
	if name.contains('%') {
		return format!("{value:.1}");
	}
	let size = value.abs();
	if size >= 1e12 {
		format!("{:.2} T", value / 1e12)
	} else if size >= 1e9 {
		format!("{:.1} B", value / 1e9)
	} else if size >= 1e6 {
		format!("{:.1} M", value / 1e6)
	} else if size >= 1e3 {
		grouped(value, 1)
	} else {
		format!("{value:.1}")
	}
}
