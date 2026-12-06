//! The readers of the NVD and of CISA's known-exploited list, shared by `ioc_check` here and
//! `advisory` beside this module.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Mutex;
use url::Url;

use rig::tool::ToolExecutionError;

use crate::loop_v1::memory::date_of;
use crate::loop_v1::tools::{
	http,
	osint::cut,
	osint_lookup::{Endpoints, under},
};

/// How long the known-exploited list is held for, in this process.
const KEV_FRESH: Duration = Duration::from_secs(86_400);
/// What NVD asks of a caller without a key: this long between two requests.
pub(super) const NVD_PAUSE: Duration = Duration::from_millis(600);

/// One request to NVD at a time, each the pause after the last.
static NVD: Mutex<Option<Instant>> = Mutex::const_new(None);

pub async fn nvd(url: &Url) -> Result<http::Answer, ToolExecutionError> {
	let mut last = NVD.lock().await;
	if let Some(read_at) = *last
		&& let Some(wait) = NVD_PAUSE.checked_sub(read_at.elapsed())
	{
		tokio::time::sleep(wait).await;
	}
	let answer = http::get(url, "application/json", &[]).await;
	*last = Some(Instant::now());
	answer
}

/// CISA's catalog of known exploited vulnerabilities, by its own names.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Kev {
	#[serde(default, rename = "catalogVersion")]
	pub(super) version: String,
	#[serde(default)]
	pub vulnerabilities: Vec<KevEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct KevEntry {
	#[serde(default, rename = "cveID")]
	pub cve: String,
	#[serde(default, rename = "vendorProject")]
	pub vendor: String,
	#[serde(default)]
	pub product: String,
	#[serde(default, rename = "vulnerabilityName")]
	pub name: String,
	#[serde(default, rename = "dateAdded")]
	pub added: String,
	#[serde(default, rename = "dueDate")]
	pub due: String,
	#[serde(default, rename = "knownRansomwareCampaignUse")]
	pub ransomware: String,
}

/// A source's lines, or why it did not answer.
pub(super) fn take(
	out: &mut String,
	failures: &mut Vec<String>,
	name: &str,
	answer: Result<String, ToolExecutionError>,
) {
	match answer {
		Ok(said) => {
			out.push_str(&said);
			out.push('\n');
		}
		Err(error) => failures.push(format!("{name}: {error}")),
	}
}

/// CISA's catalog of known exploited vulnerabilities, read once a day.
pub async fn catalog(endpoints: &Endpoints) -> Result<Kev, ToolExecutionError> {
	let url = under(&endpoints.kev, "")?;
	let body = http::daily(&url, "application/json", http::CAP, KEV_FRESH).await?;
	serde_json::from_slice(&body).map_err(|error| {
		ToolExecutionError::other(format!("the answer is not CISA's shape: {error}"))
	})
}

/// What the known-exploited list says of a CVE.
pub fn kev_line(cve: &str, kev: &Kev) -> String {
	match kev.vulnerabilities.iter().find(|entry| entry.cve == cve) {
		Some(entry) => format!(
			"known exploited: yes · on CISA's known-exploited list since {} · federal action due {} · ransomware use: {} · {}",
			date_of(&entry.added).unwrap_or_default(),
			date_of(&entry.due).unwrap_or_default(),
			if entry.ransomware.is_empty() {
				"not stated".to_string()
			} else {
				entry.ransomware.clone()
			},
			cut(
				&format!("{} {}: {}", entry.vendor, entry.product, entry.name),
				160
			)
		),
		None => format!(
			"known exploited: not on CISA's known-exploited list (catalog {}, {} entries)",
			kev.version,
			kev.vulnerabilities.len()
		),
	}
}

/// The score to read, as the end of a line: the primary one of the newest CVSS version, with
/// its vector; `none scored` when the record has none.
pub fn cvss(cve: &Value) -> String {
	// The primary score of the newest version is the one to read.
	let scored = ["cvssMetricV40", "cvssMetricV31", "cvssMetricV30"]
		.iter()
		.find_map(|group| {
			cve["metrics"][*group]
				.as_array()
				.filter(|items| !items.is_empty())
				.map(|items| {
					items
						.iter()
						.find(|item| item["type"] == "Primary")
						.unwrap_or(&items[0])
				})
		})
		.or_else(|| {
			cve["metrics"]["cvssMetricV2"]
				.as_array()
				.and_then(|items| items.first())
		});
	let Some(score) = scored else {
		return " · CVSS: none scored".to_string();
	};
	let data = &score["cvssData"];
	// Version 2 carries no severity word of its own.
	let severity = data["baseSeverity"].as_str().unwrap_or("");
	let space = if severity.is_empty() { "" } else { " " };
	let mut out = format!(
		" · CVSS {} {}{space}{severity}",
		data["version"].as_str().unwrap_or(""),
		data["baseScore"]
	);
	if let Some(vector) = data["vectorString"]
		.as_str()
		.filter(|vector| !vector.is_empty())
	{
		out.push_str(&format!(" · {vector}"));
	}
	out
}
