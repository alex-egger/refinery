//! `watch`: a feed, a page or a query, read again on its own, so that a run knows what is new.
//!
//! Surveillance here means watching what a source publishes, never a person: a watch stores what
//! a source published and says nothing about who read it. A run keeps the items that were not
//! there the time before, keyed by a guid, a digest or an address; the `gdelt` kind also keeps a
//! volume line, how many articles matched, by day. Every run says which source answered and
//! when, and a feed is what receivers heard.
//!
//! One concern a file: the tool and its actions here, the runs under [`run`], the tests
//! beside them under `tests`.

use std::sync::Arc;

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{dates, search, web};
use crate::loop_v1::{
	dotenv::Keys,
	memory::{Store, Watch, WatchKind, closed_reason, open_store},
};

mod run;
#[cfg(test)]
#[allow(
	clippy::await_holding_lock,
	reason = "every test takes its turn with the one installed file"
)]
mod tests;

use run::{run_due, run_named};
pub(crate) use run::{run_due_card, run_due_text, run_named_text};

/// The minutes between runs, when none is asked.
const DEFAULT_MINUTES: i64 = 15;
/// The most minutes one watch may wait. A day, so a watch cannot quietly go a week away.
const MOST_MINUTES: i64 = 1_440;
/// The most characters a watch's name holds.
const NAME_CHARS: usize = 60;
/// The most characters a query holds, as `web_search` takes one.
const QUERY_CHARS: usize = 500;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WatchArgs {
	/// `add`: name a watch. `list`: the watches and when each is next due. `run`: read one, or
	/// every one that is due. `remove`: take a watch and its seen items away.
	pub action: String,
	/// The watch's name, for add, run and remove.
	#[serde(default)]
	pub name: Option<String>,
	/// `feed`: an RSS or Atom feed. `page`: a page, compared with its last copy. `search`: the
	/// web searched. `gdelt`: the news GDELT sees.
	#[serde(default)]
	pub kind: Option<String>,
	/// A feed's or a page's address, or the words a search asks.
	#[serde(default)]
	pub target: Option<String>,
	/// Only this domain, such as `example.com`, for a search or a gdelt watch.
	#[serde(default)]
	pub site: Option<String>,
	/// Hands the new items to a collector leaf to filter. Not built in this step.
	#[serde(default)]
	pub ask: Option<bool>,
	/// Minutes between runs: 15 unless asked, never more than a day.
	#[serde(default)]
	pub interval_minutes: Option<u32>,
}

pub struct WatchTool;

impl Tool for WatchTool {
	const NAME: &'static str = "watch";
	type Error = ToolExecutionError;
	type Args = WatchArgs;
	type Output = String;

	fn description(&self) -> String {
		"Watch a source, not a person: a feed, a page, or a search or gdelt query, read again \
		 every so often, with what is new since the last run kept and returned. The gdelt kind \
		 also keeps a volume line, how many articles matched, by day. Surveillance here means \
		 watching what a source publishes; a watch stores what a source published and says \
		 nothing about who read it. Every run says which source answered and when, and a feed is \
		 what receivers heard."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","required":["action"],"properties":{
			"action":{"type":"string","description":"add, list, run or remove"},
			"name":{"type":"string","description":"The watch's name, for add, run and remove"},
			"kind":{"type":"string","enum":["feed","page","search","gdelt"],"description":"feed: an RSS or Atom feed; page: a page compared with its last copy; search: the web searched; gdelt: the news GDELT sees (add)"},
			"target":{"type":"string","description":"A feed's or a page's address, or the words a search asks (add)"},
			"site":{"type":"string","description":"Only this domain, such as example.com, for a search or a gdelt watch (add)"},
			"ask":{"type":"boolean","description":"Hand the new items to a collector leaf to filter (not built in this step)"},
			"interval_minutes":{"type":"integer","description":"Minutes between runs; 15 unless asked, 1440 at most (add)"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		watch_in(
			&args,
			&search::Endpoints::live(),
			&crate::loop_v1::keys::keys(),
			open_store(),
			unix_now(),
		)
		.await
	}
}

/// Now, in Unix seconds, for the due arithmetic.
pub(crate) fn unix_now() -> i64 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.map(|passed| passed.as_secs() as i64)
		.unwrap_or(0)
}

fn other(text: String) -> ToolExecutionError {
	ToolExecutionError::other(text)
}

/// A watch's next run, in Unix seconds: its last one plus its interval. One that never ran is
/// due now.
fn due_at(watch: &Watch, now_unix: i64) -> i64 {
	let interval = watch.interval_minutes.max(1) * 60;
	dates::unix(&watch.last_run).map_or(now_unix, |last| last + interval)
}

/// Whether a watch's next run has come round.
fn is_due(watch: &Watch, now_unix: i64) -> bool {
	due_at(watch, now_unix) <= now_unix
}

/// When a watch is next due, as the list says it: `due now`, `next run in 12 minutes`, or that
/// nothing has run it yet.
fn when_due(watch: &Watch, now_unix: i64) -> String {
	if watch.last_run.is_empty() {
		return "not run yet".to_string();
	}
	let due = due_at(watch, now_unix);
	if due <= now_unix {
		"due now".to_string()
	} else {
		format!("next run in {} minutes", (due - now_unix + 59) / 60)
	}
}

/// The tool's answer for given endpoints, keys, file and time, so a test gives its own.
pub(crate) async fn watch_in(
	args: &WatchArgs,
	endpoints: &search::Endpoints,
	keys: &Keys,
	store: Option<Arc<Store>>,
	now_unix: i64,
) -> Result<String, ToolExecutionError> {
	let Some(store) = store else {
		let reason = closed_reason();
		return Err(other(format!(
			"watch keeps its watches in the memory file, and none is open: {reason}"
		)));
	};
	match args.action.trim().to_ascii_lowercase().as_str() {
		"add" => add_in(args, &store).await,
		"list" => list_text(&store, now_unix).await,
		"run" => match args
			.name
			.as_deref()
			.map(str::trim)
			.filter(|n| !n.is_empty())
		{
			Some(name) => Ok(run_named(&store, name, endpoints, keys, now_unix)
				.await?
				.text),
			None => Ok(run_due(&store, endpoints, keys, now_unix).await.text),
		},
		"remove" => remove_in(args, &store).await,
		_ => Err(other(
			"action is add, list, run or remove: watch list shows what is named".to_string(),
		)),
	}
}

/// Name a watch.
async fn add_in(args: &WatchArgs, store: &Store) -> Result<String, ToolExecutionError> {
	if args.ask.unwrap_or(false) {
		return Err(other(
			"ask is left for a later step: the collector leaf that would filter a watch's new \
			 items is not called from here yet, so leave ask out and the run returns everything \
			 new"
				.to_string(),
		));
	}
	let name = args.name.as_deref().map(str::trim).unwrap_or_default();
	if name.is_empty()
		|| name.chars().count() > NAME_CHARS
		|| name.chars().any(char::is_control)
	{
		return Err(other(format!(
			"a watch needs a name of 1..={NAME_CHARS} characters on one line, not {name:?}"
		)));
	}
	let kind =
		WatchKind::parse(args.kind.as_deref().unwrap_or_default()).ok_or_else(|| {
			other(format!(
				"kind is feed, page, search or gdelt, not {:?}",
				args.kind.as_deref().unwrap_or_default().trim()
			))
		})?;
	let target = args.target.as_deref().map(str::trim).unwrap_or_default();
	match kind {
		WatchKind::Feed | WatchKind::Page => {
			web::parse_http_url(target).map_err(|error| {
				other(format!("a {kind} watch needs an http address: {error}"))
			})?;
		}
		WatchKind::Search | WatchKind::Gdelt => {
			if target.is_empty() || target.chars().count() > QUERY_CHARS {
				return Err(other(format!(
					"a {kind} watch needs words to ask, in 1..={QUERY_CHARS} characters"
				)));
			}
		}
	}
	let site = args
		.site
		.as_deref()
		.map(str::trim)
		.filter(|site| !site.is_empty())
		.unwrap_or_default();
	if site.chars().count() > 200
		|| site.chars().any(char::is_whitespace)
		|| site.contains([':', '/'])
	{
		return Err(other("a site is a domain, such as example.com".to_string()));
	}
	let minutes = args
		.interval_minutes
		.map(i64::from)
		.unwrap_or(DEFAULT_MINUTES);
	if !(1..=MOST_MINUTES).contains(&minutes) {
		return Err(other(format!(
			"interval_minutes is 1..={MOST_MINUTES}, not {minutes}"
		)));
	}
	let kept = store
		.add_watch(name, kind, target, site, minutes)
		.await
		.map_err(|error| other(format!("the watch could not be kept: {error}")))?;
	if kept.is_none() {
		return Err(other(format!(
			"a watch named {name:?} is here already; remove it first or pick another name"
		)));
	}
	Ok(format!(
		"watch: named {name} · {kind} · every {minutes} minutes · {target}{} · runs when due; \
		 watch run {name} runs it now",
		if site.is_empty() {
			String::new()
		} else {
			format!(" · site {site}")
		}
	))
}

/// The watches and when each is next due.
pub(crate) async fn list_text(
	store: &Store,
	now_unix: i64,
) -> Result<String, ToolExecutionError> {
	let watches = store
		.watches()
		.await
		.map_err(|error| other(format!("the watches could not be listed: {error}")))?;
	let mut out = format!(
		"watch: {} kept · asked {}",
		watches.len(),
		dates::stamp(now_unix)
	);
	if watches.is_empty() {
		out.push_str(" · none is named here; watch add names one");
		return Ok(out);
	}
	for (at, watch) in watches.iter().enumerate() {
		out.push_str(&format!(
			"\n{}. {} · {} · every {} minutes · {}{} · {}",
			at + 1,
			watch.name,
			watch.kind,
			watch.interval_minutes,
			when_due(watch, now_unix),
			if watch.last_run.is_empty() {
				String::new()
			} else {
				format!(" · last run {}", watch.last_run)
			},
			watch.target,
		));
		if !watch.last_volume.is_empty() {
			out.push_str(&format!("\n   volume: {}", watch.last_volume));
		}
	}
	Ok(out)
}

/// Take a watch away.
async fn remove_in(args: &WatchArgs, store: &Store) -> Result<String, ToolExecutionError> {
	let name = args.name.as_deref().map(str::trim).unwrap_or_default();
	if name.is_empty() {
		return Err(other("remove takes the watch's name".to_string()));
	}
	let gone = store
		.remove_watch(name)
		.await
		.map_err(|error| other(format!("the watch could not be removed: {error}")))?;
	if !gone {
		return Err(other(format!("no watch named {name} is here")));
	}
	Ok(format!("watch: removed {name}, with the items it saw"))
}
