//! Tools that are named and not built.
//!
//! Each one has its name, what it is for, and the arguments it will take. Its `call` is a
//! `todo!` that says what is left. None is mounted, so no model can reach one: a `todo!()` a
//! model could call would end a run with a panic. The test below keeps it that way. Building one
//! means writing its `call` and its tests, then adding it where `csv_profile` is registered, and
//! taking its name off [`PLANNED`].

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

/// Every tool that is named here, by the name it will be mounted under.
pub(crate) const PLANNED: &[&str] = &[
	"advisory_lookup",
	"contract_lookup",
	"image_read",
	"spc_chart",
	"datasheet_lookup",
	"country_profile",
	"case_lookup",
	"edgar_filing",
];

#[derive(Debug, Clone, Deserialize)]
pub struct AdvisoryLookupArgs {
	/// A CVE ID, such as `CVE-2024-3094`.
	#[serde(default)]
	pub id: Option<String>,
	/// Words to look for in the descriptions, when no ID is given.
	#[serde(default)]
	pub keyword: Option<String>,
	/// `nvd` (the default), `kev` for the known-exploited list, or `both`.
	#[serde(default)]
	pub source: Option<String>,
}

/// For the cyber specialist.
pub struct AdvisoryLookup;

impl Tool for AdvisoryLookup {
	const NAME: &'static str = "advisory_lookup";
	type Error = ToolExecutionError;
	type Args = AdvisoryLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"One public advisory by CVE ID, or the known-exploited list by a keyword: when it was published, whether it is known to be exploited, and the version that fixes it."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"id":{"type":"string","description":"A CVE ID, such as CVE-2024-3094"},
			"keyword":{"type":"string","description":"Words to look for, when no ID is given"},
			"source":{"type":"string","enum":["nvd","kev","both"],"description":"nvd unless asked"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let _ = args;
		todo!(
			"advisory_lookup: fetch https://services.nvd.nist.gov/rest/json/cves/2.0?cveId=… and \
			 the CISA known-exploited JSON feed through `web::client_builder()`; wait 600 ms \
			 between NVD requests, which is its term without a key; cut each description to \
			 its first paragraph; say which source answered"
		)
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct ContractLookupArgs {
	/// A recipient's name, or a part of one.
	#[serde(default)]
	pub recipient: Option<String>,
	/// An awarding agency or sub-agency, by name.
	#[serde(default)]
	pub agency: Option<String>,
	/// A NAICS code, such as `336414`.
	#[serde(default)]
	pub naics: Option<String>,
	/// The most awards to return: 20 unless asked, 100 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

/// For the defense specialist.
pub struct ContractLookup;

impl Tool for ContractLookup {
	const NAME: &'static str = "contract_lookup";
	type Error = ToolExecutionError;
	type Args = ContractLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"US federal awards by recipient, agency or NAICS code, from USASpending's public API: who holds them, for how much, and until when."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"recipient":{"type":"string","description":"A recipient's name, or a part of one"},
			"agency":{"type":"string","description":"An awarding agency, by name"},
			"naics":{"type":"string","description":"A NAICS code, such as 336414"},
			"limit":{"type":"integer","description":"The most awards to return; 20 unless asked, 100 at most"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let _ = args;
		todo!(
			"contract_lookup: POST https://api.usaspending.gov/api/v2/search/spending_by_award/ \
			 with one of recipient, agency or NAICS set, through `web::client_builder()`; refuse a \
			 call that names none of the three; answer each award with its recipient, its agency, \
			 its description cut to one line, its amount and its period"
		)
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct ImageReadArgs {
	/// An image in the workspace: PNG, JPEG or WebP.
	pub file: String,
	/// What to look at, when the question is a narrow one.
	#[serde(default)]
	pub question: Option<String>,
}

/// For any role that has to see a diagram, a photo or a frame.
pub struct ImageRead;

impl Tool for ImageRead {
	const NAME: &'static str = "image_read";
	type Error = ToolExecutionError;
	type Args = ImageReadArgs;
	type Output = String;

	fn description(&self) -> String {
		"What is in an image file in the workspace, in a sentence or two, or as the answer to a question about it."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"file":{"type":"string","description":"An image in the workspace"},
			"question":{"type":"string","description":"What to look at, when the question is a narrow one"}
		},"required":["file"]})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let _ = args;
		todo!(
			"image_read: needs a model that sees images. Resolve the path through \
			 `resolve_workspace_path`, bound the file's size as `pdf_read` bounds its own, and \
			 send it to the provider's vision model with the question. With the model on this \
			 machine, say that it cannot see"
		)
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpcChartArgs {
	pub file: String,
	/// The numeric column to chart. The first numeric one when omitted.
	#[serde(default)]
	pub column: Option<String>,
	/// A column that groups the rows into subgroups. Without it, each row is one point.
	#[serde(default)]
	pub subgroup: Option<String>,
	/// `,`, `tab`, `;` or `|`. Sniffed when omitted.
	#[serde(default)]
	pub delimiter: Option<String>,
}

/// For the manufacturing specialist.
pub struct SpcChart;

impl Tool for SpcChart {
	const NAME: &'static str = "spc_chart";
	type Error = ToolExecutionError;
	type Args = SpcChartArgs;
	type Output = String;

	fn description(&self) -> String {
		"A control chart for one numeric column of a workspace CSV or TSV: the centre line, the three-sigma limits, the points beyond them, and the runs on one side."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"file":{"type":"string","description":"A CSV or TSV in the workspace"},
			"column":{"type":"string","description":"The numeric column to chart; the first numeric one when omitted"},
			"subgroup":{"type":"string","description":"A column that groups the rows; without it each row is one point"},
			"delimiter":{"type":"string","description":", tab, ; or |; sniffed when omitted"}
		},"required":["file"]})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let _ = args;
		todo!(
			"spc_chart: read the column with `csv`, as `profile_csv` does; the centre line and \
			 the three-sigma limits from the moving range when each row is a point, and from the \
			 subgroup ranges when `subgroup` is named; a point beyond a limit, and a run of eight \
			 on one side; the same workspace bounds and output cap as `csv_profile`"
		)
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct DatasheetLookupArgs {
	/// A part number, such as `TPS62840DLCR`.
	pub part: String,
	/// The manufacturer, when the part number alone does not say.
	#[serde(default)]
	pub manufacturer: Option<String>,
}

/// For the hardware specialist.
pub struct DatasheetLookup;

impl Tool for DatasheetLookup {
	const NAME: &'static str = "datasheet_lookup";
	type Error = ToolExecutionError;
	type Args = DatasheetLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"A part's datasheet by part number: who makes it, what it is, the package, the supply and temperature range, and a link to the PDF."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"part":{"type":"string","description":"A part number, such as TPS62840DLCR"},
			"manufacturer":{"type":"string","description":"The manufacturer, when the part number alone does not say"}
		},"required":["part"]})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let _ = args;
		todo!(
			"datasheet_lookup: find the manufacturer's own page for the part through \
			 `web::client_builder()` and read the first page of the datasheet for the package, the \
			 supply range and the temperature range. Never quote a limit that was not read from \
			 the PDF; a part that cannot be found is said so, and nothing is guessed"
		)
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct CountryProfileArgs {
	/// A country's name or ISO 3166-1 alpha-3 code, such as `VNM`.
	pub country: String,
	/// World Bank indicators, such as `NY.GDP.MKTP.CD` or `SP.POP.TOTL`. A default set when omitted.
	#[serde(default)]
	pub indicators: Option<Vec<String>>,
	/// The last year wanted. The latest year each indicator has, when omitted.
	#[serde(default)]
	pub year: Option<String>,
}

/// For the geopolitical analyst.
pub struct CountryProfile;

impl Tool for CountryProfile {
	const NAME: &'static str = "country_profile";
	type Error = ToolExecutionError;
	type Args = CountryProfileArgs;
	type Output = String;

	fn description(&self) -> String {
		"Public indicators for a country from the World Bank: population, GDP, GDP per capita, inflation, unemployment, trade, each with the year it was measured."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"country":{"type":"string","description":"A country's name, or its three-letter code such as VNM"},
			"indicators":{"type":"array","items":{"type":"string"},"description":"World Bank indicator codes; a default set when omitted"},
			"year":{"type":"string","description":"The last year wanted; the latest each indicator has when omitted"}
		},"required":["country"]})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let _ = args;
		todo!(
			"country_profile: GET https://api.worldbank.org/v2/country/{{code}}/indicator/{{code}}?format=json \
			 through `web::client_builder()`, with the three-letter code looked up from /country \
			 first when a name is given. Answer each indicator with its value and the year it was \
			 measured, and say which indicator had nothing for a recent year"
		)
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct CaseLookupArgs {
	/// A citation, such as `347 U.S. 483` or `410 U.S. 113`.
	#[serde(default)]
	pub citation: Option<String>,
	/// A docket number, such as `21-476` or `1:21-cv-04015`.
	#[serde(default)]
	pub docket: Option<String>,
}

/// For the legal analyst.
pub struct CaseLookup;

impl Tool for CaseLookup {
	const NAME: &'static str = "case_lookup";
	type Error = ToolExecutionError;
	type Args = CaseLookupArgs;
	type Output = String;

	fn description(&self) -> String {
		"One US court case by citation or docket, from a public source: the court, the dates, the citation, and where the opinion begins."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"citation":{"type":"string","description":"A citation, such as 347 U.S. 483"},
			"docket":{"type":"string","description":"A docket number, such as 21-476"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let _ = args;
		todo!(
			"case_lookup: GET https://www.courtlistener.com/api/rest/v4/search/?q=… or with `o=` for \
			 a docket, through `web::client_builder()`. Refuse a call that names neither. Answer \
			 with the court, the date decided, the citation and the first lines of the opinion. \
			 Later treatment only from what the answer states, and never a claim that a case is \
			 still good law"
		)
	}
}

#[derive(Debug, Clone, Deserialize)]
pub struct EdgarFilingArgs {
	/// A ticker or a CIK, such as `AAPL` or `0000320193`.
	pub company: String,
	/// `10-K`, `10-Q`, `8-K`, `DEF 14A`. Every form when omitted.
	#[serde(default)]
	pub form: Option<String>,
	/// The most filings to return: 20 unless asked, 100 at most.
	#[serde(default)]
	pub limit: Option<usize>,
}

/// For the accounting and CFO strategist.
pub struct EdgarFiling;

impl Tool for EdgarFiling {
	const NAME: &'static str = "edgar_filing";
	type Error = ToolExecutionError;
	type Args = EdgarFilingArgs;
	type Output = String;

	fn description(&self) -> String {
		"A US public company's filings from SEC EDGAR by ticker or CIK: the form, the period, the date filed, and the link to the document."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"company":{"type":"string","description":"A ticker or a CIK, such as AAPL"},
			"form":{"type":"string","description":"10-K, 10-Q, 8-K, DEF 14A; every form when omitted"},
			"limit":{"type":"integer","description":"The most filings to return; 20 unless asked, 100 at most"}
		},"required":["company"]})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		let _ = args;
		todo!(
			"edgar_filing: map the ticker to a CIK with https://www.sec.gov/files/company_tickers.json, \
			 then GET https://data.sec.gov/submissions/CIK##########.json, through \
			 `web::client_builder()` with a User-Agent that names the harness and a contact, which \
			 is the SEC's condition for using the API. Answer each filing with its form, its \
			 period, the date it was filed and the URL of its primary document"
		)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::loop_v1::{
		swarm::role_launch::CANONICAL_ROLE_NAMES,
		tools::{ROOT_NATIVE_TOOL_NAMES, ToolRegistry, tool_pack::ToolPackRequest},
	};

	/// A `todo!()` is a panic. So long as a tool's body is one, it is mounted nowhere: not in the
	/// root's registry, and in no worker's pack.
	#[test]
	fn a_planned_tool_is_mounted_nowhere_until_its_body_is_written() {
		let named = [
			<AdvisoryLookup as Tool>::NAME,
			<ContractLookup as Tool>::NAME,
			<ImageRead as Tool>::NAME,
			<SpcChart as Tool>::NAME,
			<DatasheetLookup as Tool>::NAME,
			<CountryProfile as Tool>::NAME,
			<CaseLookup as Tool>::NAME,
			<EdgarFiling as Tool>::NAME,
		];
		assert_eq!(named, PLANNED);
		let mut mounted: Vec<String> = ToolRegistry::new_lazy(&[])
			.server
			.snapshot()
			.names()
			.map(str::to_string)
			.collect();
		for role in CANONICAL_ROLE_NAMES {
			for name in
				super::super::tool_pack::compile(&ToolPackRequest::new(role, 1, 4)).names
			{
				mounted.push((*name).to_string());
			}
		}
		for name in named {
			assert!(
				!mounted.iter().any(|live| live == name),
				"`{name}` is mounted with a `todo!()` for its body"
			);
			assert!(!ROOT_NATIVE_TOOL_NAMES.contains(&name));
		}
	}

	#[test]
	fn a_planned_tool_takes_the_arguments_it_names() {
		let args: ContractLookupArgs =
			serde_json::from_value(json!({ "naics": "336414" })).unwrap();
		assert_eq!(args.naics.as_deref(), Some("336414"));
		assert!(
			serde_json::from_value::<ImageReadArgs>(json!({})).is_err(),
			"`file` is required"
		);
		let args: EdgarFilingArgs =
			serde_json::from_value(json!({ "company": "AAPL" })).unwrap();
		assert_eq!(args.company, "AAPL");
		assert!(
			serde_json::from_value::<CountryProfileArgs>(json!({})).is_err(),
			"`country` is required"
		);
		let args: CaseLookupArgs =
			serde_json::from_value(json!({ "docket": "21-476" })).unwrap();
		assert_eq!(args.docket.as_deref(), Some("21-476"));
	}
}
