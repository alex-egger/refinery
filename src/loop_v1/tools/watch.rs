//! `watch`: a feed, a page or a query, read again on its own, so that a run knows what is new.
//!
//! Surveillance here means watching what a source publishes, never a person: a watch stores what
//! a source published and says nothing about who read it. A run keeps the items that were not
//! there the time before, keyed by a guid, a digest or an address; the `gdelt` kind also keeps a
//! volume line, how many articles matched, by day. Every run says which source answered and
//! when, and a feed is what receivers heard.

use std::{
	collections::BTreeMap,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	time::Duration,
};

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{dates, rss, search, web};
use crate::loop_v1::{
	dotenv::Keys,
	memory::{Origin, Seen, Store, Watch, WatchKind, closed_reason, counted, open_store},
};

/// The minutes between runs, when none is asked.
const DEFAULT_MINUTES: i64 = 15;
/// The most minutes one watch may wait. A day, so a watch cannot quietly go a week away.
const MOST_MINUTES: i64 = 1_440;
/// The most characters a watch's name holds.
const NAME_CHARS: usize = 60;
/// The most characters a query holds, as `web_search` takes one.
const QUERY_CHARS: usize = 500;
/// The most articles one search or gdelt run asks for.
const ASKED_FOR: usize = 20;
/// The most new items one answer shows.
const SHOWN: usize = 20;
/// The most characters of an item's text that are shown.
const SHOWN_CHARS: usize = 300;
/// How far back the last copy of a page is looked for, to say what changed.
const PREVIOUS_WITHIN: Duration = Duration::from_secs(86_400 * 365 * 5);
/// The most changed lines one page answer shows of each side.
const CHANGED_LINES: usize = 4;

/// One run of the due watches at a time: the loop's tick must not start a second while one is
/// still going.
static RUNNING: AtomicBool = AtomicBool::new(false);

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

/// A run of one watch that came to nothing: the source is named, with why it stayed silent.
fn stayed_silent(watch: &Watch, why: impl std::fmt::Display) -> ToolExecutionError {
	other(format!("watch {} stayed silent: {why}", watch.name))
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

/// What a run came back with, and whether anything in it is worth a card: something new, or a
/// source that stayed silent.
#[derive(Debug)]
struct Ran {
	text: String,
	noteworthy: bool,
}

/// Run one watch, or everything that is due.
async fn run_in(
	name: Option<&str>,
	store: &Store,
	endpoints: &search::Endpoints,
	keys: &Keys,
	now_unix: i64,
) -> Result<Ran, ToolExecutionError> {
	let Some(name) = name else {
		let watches = store
			.watches()
			.await
			.map_err(|error| other(format!("the watches could not be listed: {error}")))?;
		let due: Vec<&Watch> = watches
			.iter()
			.filter(|watch| is_due(watch, now_unix))
			.collect();
		if due.is_empty() {
			let said = if watches.is_empty() {
				"no watch is named here; watch add names one".to_string()
			} else {
				format!("nothing is due · asked {}", dates::stamp(now_unix))
			};
			return Ok(Ran {
				text: format!("watch: {said}"),
				noteworthy: false,
			});
		}
		let mut out = format!(
			"watch: {} due · asked {}",
			due.len(),
			dates::stamp(now_unix)
		);
		let mut noteworthy = false;
		for watch in due {
			match run_one(watch, store, endpoints, keys, now_unix).await {
				Ok(ran) => {
					noteworthy |= ran.noteworthy;
					out.push('\n');
					out.push_str(&ran.text);
				}
				Err(error) => {
					noteworthy = true;
					out.push_str(&format!("\n{error}"));
				}
			}
		}
		return Ok(Ran {
			text: out,
			noteworthy,
		});
	};
	let watch = store
		.watch_named(name)
		.await
		.map_err(|error| other(format!("the watches could not be read: {error}")))?;
	let Some(watch) = watch else {
		return Err(other(format!(
			"no watch named {name} is here; watch list says which are"
		)));
	};
	let ran = run_one(&watch, store, endpoints, keys, now_unix).await?;
	Ok(Ran {
		text: format!("watch: {}", ran.text),
		noteworthy: ran.noteworthy,
	})
}

/// Run one watch now, whether or not it is due. An error says which source stayed silent.
async fn run_one(
	watch: &Watch,
	store: &Store,
	endpoints: &search::Endpoints,
	keys: &Keys,
	now_unix: i64,
) -> Result<Ran, ToolExecutionError> {
	match watch.kind {
		WatchKind::Feed => run_feed(watch, store, now_unix).await,
		WatchKind::Page => run_page(watch, store, now_unix).await,
		WatchKind::Search | WatchKind::Gdelt => {
			run_query(watch, store, endpoints, keys, now_unix).await
		}
	}
}

/// Cut `text` to `max` characters, with an ellipsis when something was left out.
fn cut(text: &str, max: usize) -> String {
	let mut cut: String = text.chars().take(max).collect();
	if cut.chars().count() < text.chars().count() {
		cut.push('…');
	}
	cut
}

/// A feed, read whole, with the items the watch has not seen kept and returned.
async fn run_feed(
	watch: &Watch,
	store: &Store,
	now_unix: i64,
) -> Result<Ran, ToolExecutionError> {
	let url =
		web::parse_http_url(&watch.target).map_err(|error| stayed_silent(watch, error))?;
	let feed = rss::parse_feed(&url)
		.await
		.map_err(|error| stayed_silent(watch, error))?;
	let first_run = watch.last_run.is_empty();
	let mut items: Vec<(String, String, String, String)> = Vec::new();
	let mut ids: Vec<Option<i64>> = Vec::new();
	for (at, item) in feed.items.iter().enumerate() {
		// An item that points nowhere is known by its place in the feed, as feed_read names it,
		// and keyed by what the feed itself makes of the item.
		let link = item
			.link
			.clone()
			.unwrap_or_else(|| format!("{url}#item-{}", at + 1));
		let key = item.link.clone().unwrap_or_else(|| {
			web::hex(format!("{url}\n{}\n{}", item.title, item.at).as_bytes())
		});
		let kept = rss::keep_item(store, &url, &link, item).await;
		items.push((key, item.title.clone(), link, item.at.clone()));
		ids.push(match kept {
			rss::Kept::Now(id) | rss::Kept::Already(id) => Some(id),
			rss::Kept::None => None,
		});
	}
	let seen: Vec<Seen> = items
		.iter()
		.map(|(key, title, link, published_at)| Seen {
			key,
			title,
			url: link,
			published_at,
		})
		.collect();
	let kept = store
		.record_run(watch.id, &dates::stamp(now_unix), "", &seen)
		.await
		.map_err(|error| other(format!("the run could not be recorded: {error}")))?;
	let fresh: Vec<usize> = kept
		.iter()
		.enumerate()
		.filter_map(|(at, kept)| kept.is_some().then_some(at))
		.collect();
	let mut out = format!(
		"{} · {} · {} new of {} in the feed · {} at {} · asked {}{}",
		watch.name,
		watch.kind,
		fresh.len(),
		feed.items.len(),
		feed.kind,
		url.host_str().unwrap_or(""),
		dates::stamp(now_unix),
		if first_run {
			" · first run: everything in the feed noted, and the next says what is new"
		} else {
			""
		},
	);
	if fresh.len() > SHOWN {
		out.push_str(&format!(" · the first {SHOWN} shown"));
	}
	for at in fresh.iter().take(SHOWN) {
		let (_, title, link, published_at) = &items[*at];
		out.push_str(&format!(
			"\n{}",
			item_line(title, link, published_at, ids[*at])
		));
		if !feed.items[*at].text.is_empty() {
			out.push_str(&format!("\n   {}", cut(&feed.items[*at].text, SHOWN_CHARS)));
		}
	}
	out.push_str("\na feed is what receivers heard, not everything the site published");
	Ok(Ran {
		text: out,
		noteworthy: !fresh.is_empty() || first_run,
	})
}

/// One new item as an answer shows it: its source's number, and when the feed dated it.
fn item_line(title: &str, url: &str, published_at: &str, id: Option<i64>) -> String {
	let numbered = id.map(|id| format!("[S{id}] ")).unwrap_or_default();
	let published = if published_at.is_empty() {
		String::new()
	} else {
		format!(" · published {published_at}")
	};
	format!("{numbered}{title} · {url}{published}")
}

/// A page, fetched again, kept, and compared with the copy of the run before.
async fn run_page(
	watch: &Watch,
	store: &Store,
	now_unix: i64,
) -> Result<Ran, ToolExecutionError> {
	let url =
		web::parse_http_url(&watch.target).map_err(|error| stayed_silent(watch, error))?;
	let (page, read) = web::read(&url)
		.await
		.map_err(|error| stayed_silent(watch, error))?;
	if !web::whole(&page) {
		return Err(stayed_silent(
			watch,
			format!(
				"{} answered {}",
				url.host_str().unwrap_or("the site"),
				page.status
			),
		));
	}
	let digest = web::hex(&page.body);
	let seen = store
		.seen_keys(watch.id)
		.await
		.map_err(|error| other(format!("the seen items could not be read: {error}")))?;
	if seen.contains(&digest) {
		// Nothing changed: the run still counts, so the next one knows this one happened.
		store
			.record_run(watch.id, &dates::stamp(now_unix), "", &[])
			.await
			.map_err(|error| other(format!("the run could not be recorded: {error}")))?;
		let last = if watch.last_run.is_empty() {
			"the run before".to_string()
		} else {
			format!("the run of {}", watch.last_run)
		};
		return Ok(Ran {
			text: format!(
				"{} · {} · no change from {} · asked {} · {url}",
				watch.name,
				watch.kind,
				last,
				dates::stamp(now_unix),
			),
			noteworthy: false,
		});
	}
	// The copy of the run before, read before the new one is kept: otherwise `latest` finds
	// this run's own.
	let previous = store
		.latest(url.as_str(), PREVIOUS_WITHIN)
		.await
		.map_err(|error| other(format!("the last copy could not be read: {error}")))?;
	let first_run = watch.last_run.is_empty();
	let title = read.title(&page.final_url).to_string();
	let kept = web::keep(&web::source(
		url.as_str(),
		&page,
		Origin::Web,
		"",
		"",
		&title,
		read.units(),
	))
	.await;
	let recorded = store
		.record_run(
			watch.id,
			&dates::stamp(now_unix),
			"",
			&[Seen {
				key: &digest,
				title: &title,
				url: url.as_str(),
				published_at: "",
			}],
		)
		.await
		.map_err(|error| other(format!("the run could not be recorded: {error}")))?;
	let mut out = format!(
		"{} · {} · {} · asked {} · {url}{}",
		watch.name,
		watch.kind,
		if first_run {
			"first run: the page as it is now is what later runs are compared with"
		} else {
			"changed"
		},
		dates::stamp(now_unix),
		match kept {
			Some(id) => format!(" · kept as [S{id}]"),
			None => String::new(),
		},
	);
	if let Some(previous) = previous {
		let (now_text, _) = read.shown(1_000_000);
		for said in changed_lines(&previous.whole(), &now_text) {
			out.push_str(&format!("\n   {said}"));
		}
	}
	Ok(Ran {
		text: out,
		noteworthy: matches!(recorded.first(), Some(Some(_))) || first_run,
	})
}

/// The first places where two texts part, as `was:` and `now:` lines, bounded.
fn changed_lines(was: &str, is_now: &str) -> Vec<String> {
	fn lines(text: &str) -> Vec<&str> {
		text.lines()
			.map(str::trim)
			.filter(|line| !line.is_empty())
			.collect()
	}
	let old = lines(was);
	let new = lines(is_now);
	let mut head = 0;
	while head < old.len() && head < new.len() && old[head] == new[head] {
		head += 1;
	}
	let mut tail = 0;
	while tail < old.len() - head
		&& tail < new.len() - head
		&& old[old.len() - 1 - tail] == new[new.len() - 1 - tail]
	{
		tail += 1;
	}
	let middle = |lines: &[&str]| {
		lines
			.iter()
			.take(CHANGED_LINES)
			.map(|line| cut(line, 160))
			.collect::<Vec<_>>()
			.join(" / ")
	};
	let mut out = Vec::new();
	let was_middle = middle(&old[head..old.len() - tail]);
	let now_middle = middle(&new[head..new.len() - tail]);
	if !was_middle.is_empty() {
		out.push(format!("was: {was_middle}"));
	}
	if !now_middle.is_empty() {
		out.push(format!("now: {now_middle}"));
	}
	if out.is_empty() {
		out.push("the words moved without a line to point at".to_string());
	}
	out
}

/// A search or the news of GDELT, asked again, with the articles the watch has not seen kept.
async fn run_query(
	watch: &Watch,
	store: &Store,
	endpoints: &search::Endpoints,
	keys: &Keys,
	now_unix: i64,
) -> Result<Ran, ToolExecutionError> {
	let gdelt = watch.kind == WatchKind::Gdelt;
	let hits = if gdelt {
		search::gdelt_hits(&watch.target, site_of(watch), ASKED_FOR, endpoints)
			.await
			.map_err(|error| stayed_silent(watch, error))?
	} else {
		search::hits_for(&watch.target, site_of(watch), ASKED_FOR, endpoints, keys)
			.await
			.map_err(|error| stayed_silent(watch, error))?
	};
	let volume = if gdelt {
		volume_line(&hits)
	} else {
		String::new()
	};
	let seen: Vec<Seen> = hits
		.iter()
		.map(|hit| Seen {
			key: &hit.url,
			title: &hit.title,
			url: &hit.url,
			published_at: &hit.date,
		})
		.collect();
	let kept = store
		.record_run(watch.id, &dates::stamp(now_unix), &volume, &seen)
		.await
		.map_err(|error| other(format!("the run could not be recorded: {error}")))?;
	let fresh: Vec<usize> = kept
		.iter()
		.enumerate()
		.filter_map(|(at, kept)| kept.is_some().then_some(at))
		.collect();
	let first_run = watch.last_run.is_empty();
	let mut out = format!(
		"{} · {} · {} new{} of {} {} · {} · asked {} · {}",
		watch.name,
		watch.kind,
		fresh.len(),
		if first_run {
			" (first run: everything found noted, and the next says what is new)"
		} else {
			""
		},
		hits.len(),
		if gdelt { "matched" } else { "found" },
		if gdelt {
			"GDELT".to_string()
		} else {
			search::auto_backend_name(keys).to_string()
		},
		dates::stamp(now_unix),
		watch.target,
	);
	if fresh.len() > SHOWN {
		out.push_str(&format!(" · the first {SHOWN} shown"));
	}
	for (shown, at) in fresh.iter().take(SHOWN).enumerate() {
		let hit = &hits[*at];
		out.push_str(&format!("\n{}. {} — {}", shown + 1, hit.title, hit.url));
		let mut said = String::new();
		if !hit.date.is_empty() {
			said.push_str(&format!("published {} · ", &hit.date[..10]));
		}
		if !hit.snippet.is_empty() {
			said.push_str(&cut(&hit.snippet, SHOWN_CHARS));
		}
		if !said.is_empty() {
			out.push_str(&format!("\n   {}", said.trim_end_matches(" · ")));
		}
	}
	if gdelt {
		out.push_str(&format!("\nvolume: {volume}"));
	} else {
		out.push_str("\na hit is not a source: fetch it with web_fetch to cite it");
	}
	Ok(Ran {
		text: out,
		noteworthy: !fresh.is_empty() || first_run,
	})
}

/// The domain a search or a gdelt watch keeps, when it keeps one.
fn site_of(watch: &Watch) -> Option<&str> {
	if watch.site.is_empty() {
		None
	} else {
		Some(&watch.site)
	}
}

/// How many articles matched, by the day each was seen: the `gdelt` kind's volume line.
fn volume_line(hits: &[search::Hit]) -> String {
	let mut days: BTreeMap<&str, usize> = BTreeMap::new();
	let mut dated = 0;
	for hit in hits {
		if let Some(day) = hit.date.get(..10) {
			*days.entry(day).or_default() += 1;
			dated += 1;
		}
	}
	let by_day = days
		.iter()
		.map(|(day, count)| format!("{day} ×{count}"))
		.collect::<Vec<_>>()
		.join(", ");
	match (by_day.is_empty(), dated == hits.len()) {
		(true, _) => format!(
			"{} matched, none of them dated",
			counted(hits.len() as i64, "article")
		),
		(false, true) => format!(
			"{} matched: {by_day}",
			counted(hits.len() as i64, "article")
		),
		(false, false) => format!(
			"{} matched, {} dated: {by_day}",
			counted(hits.len() as i64, "article"),
			dated
		),
	}
}

/// Everything that is due, run now: what `/watch run` and `refinery memory watch run` show.
async fn run_due(
	store: &Store,
	endpoints: &search::Endpoints,
	keys: &Keys,
	now_unix: i64,
) -> Ran {
	match run_in(None, store, endpoints, keys, now_unix).await {
		Ok(ran) => ran,
		Err(error) => Ran {
			text: format!("{error}"),
			noteworthy: true,
		},
	}
}

/// What `refinery memory watch run` and `/watch run` show.
pub(crate) async fn run_due_text(store: &Store) -> String {
	run_due(
		store,
		&search::Endpoints::live(),
		&crate::loop_v1::keys::keys(),
		unix_now(),
	)
	.await
	.text
}

/// One watch by name, run now: what `/watch run <name>` shows.
pub(crate) async fn run_named_text(
	store: &Store,
	name: &str,
) -> Result<String, ToolExecutionError> {
	run_named(
		store,
		name,
		&search::Endpoints::live(),
		&crate::loop_v1::keys::keys(),
		unix_now(),
	)
	.await
	.map(|ran| ran.text)
}

/// One watch by name, run now, with the source of its questions given.
async fn run_named(
	store: &Store,
	name: &str,
	endpoints: &search::Endpoints,
	keys: &Keys,
	now_unix: i64,
) -> Result<Ran, ToolExecutionError> {
	run_in(Some(name), store, endpoints, keys, now_unix).await
}

/// The loop's tick: run everything that is due, and answer a card only when something is new or
/// a source stayed silent. `None` when nothing is worth one, or when a run is already going.
pub(crate) async fn run_due_card(store: Arc<Store>) -> Option<String> {
	if RUNNING.swap(true, Ordering::SeqCst) {
		return None;
	}
	let ran = run_due(
		&store,
		&search::Endpoints::live(),
		&crate::loop_v1::keys::keys(),
		unix_now(),
	)
	.await;
	RUNNING.store(false, Ordering::SeqCst);
	ran.noteworthy.then_some(ran.text)
}

#[cfg(test)]
#[allow(
	clippy::await_holding_lock,
	reason = "every test takes its turn with the one installed file"
)]
mod tests {
	use std::{
		io::{Read, Write},
		sync::Arc,
	};

	use super::*;
	use crate::loop_v1::memory::{TAKEN, install_for_tests, reset_for_tests};
	use crate::loop_v1::tools::http::standin;

	/// 2026-12-06T02:03:00Z.
	const NOW: i64 = 1_796_522_580;
	const STAMP: &str = "2026-12-06T02:03:00Z";

	/// Every test that touches the installed file takes its turn: a sibling reading the file
	/// another test installed would do so on that test's pool.
	fn turn() -> std::sync::MutexGuard<'static, ()> {
		TAKEN.lock().unwrap_or_else(|error| error.into_inner())
	}

	const RSS: &str = r#"<?xml version="1.0"?><rss version="2.0"><channel>
<title>Coast Guard &amp; acquisitions</title><link>https://a.test/</link>
<item><title>Cutter contract awarded</title><link>https://a.test/cutter</link><description><![CDATA[The service awards <b>12 hulls</b> to a yard.]]></description><pubDate>Mon, 01 Dec 2026 10:00:00 GMT</pubDate></item>
<item><title>Second item</title><link>https://a.test/second</link><description>More of the same.</description><pubDate>Tue, 02 Dec 2026 11:00:00 GMT</pubDate></item>
</channel></rss>"#;

	/// The feed at `/rss` on this machine, and what was asked of it.
	fn feed_site() -> String {
		let (base, _seen) = standin::serve(vec![standin::route(
			"/rss",
			200,
			"application/rss+xml",
			RSS,
		)]);
		base
	}

	/// A store on a file of its own, installed, so the tool's own paths find it.
	async fn opened() -> Arc<Store> {
		let pool = sqlx::sqlite::SqlitePoolOptions::new()
			.max_connections(1)
			.connect("sqlite::memory:")
			.await
			.unwrap();
		sqlx::migrate!().run(&pool).await.unwrap();
		let store = Arc::new(Store::on(pool, "/work/app"));
		install_for_tests(Arc::clone(&store));
		store
	}

	fn watch_args(action: &str, name: &str, kind: &str, target: &str) -> WatchArgs {
		WatchArgs {
			action: action.to_string(),
			name: (!name.is_empty()).then(|| name.to_string()),
			kind: (!kind.is_empty()).then(|| kind.to_string()),
			target: (!target.is_empty()).then(|| target.to_string()),
			site: None,
			ask: None,
			interval_minutes: None,
		}
	}

	fn feed_watch(id: i64, target: &str, last_run: &str) -> Watch {
		Watch {
			id,
			name: "coastguard".to_string(),
			kind: WatchKind::Feed,
			target: target.to_string(),
			site: String::new(),
			interval_minutes: 15,
			last_run: last_run.to_string(),
			last_volume: String::new(),
		}
	}

	#[tokio::test]
	async fn without_a_file_open_every_action_is_one_sentence() {
		let _turn = turn();
		for action in ["add", "list", "run", "remove"] {
			let said = watch_in(
				&watch_args(action, "coastguard", "feed", "https://a.test/rss"),
				&search::Endpoints::live(),
				&Keys::default(),
				None,
				NOW,
			)
			.await
			.expect_err("no file")
			.to_string();
			assert!(
				said.contains("watch keeps its watches in the memory file, and none is open"),
				"{action}: {said}"
			);
		}
	}

	#[tokio::test]
	async fn a_feed_run_keeps_the_new_items_and_the_next_run_says_there_are_none() {
		let _turn = turn();
		let base = feed_site();
		let store = opened().await;
		let said = watch_in(
			&watch_args("add", "coastguard", "feed", &format!("{base}/rss")),
			&search::Endpoints::live(),
			&Keys::default(),
			Some(Arc::clone(&store)),
			NOW,
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			said.starts_with("watch: named coastguard · feed · every 15 minutes · "),
			"{said}"
		);
		let named = store.watch_named("coastguard").await.unwrap().unwrap();
		let ran = run_one(
			&named,
			&store,
			&search::Endpoints::live(),
			&Keys::default(),
			NOW,
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			ran.text.starts_with(&format!(
				"coastguard · feed · 2 new of 2 in the feed · RSS 2.0 at 127.0.0.1 · asked \
				 {STAMP} · first run"
			)),
			"{}",
			ran.text
		);
		assert!(
			ran.text.contains(
				"[S1] Cutter contract awarded · https://a.test/cutter · published \
				 2026-12-01T10:00:00Z"
			),
			"{}",
			ran.text
		);
		assert!(
			ran.text.ends_with(
				"a feed is what receivers heard, not everything the site published"
			),
			"{}",
			ran.text
		);
		assert!(ran.noteworthy);
		let stored = store
			.latest("https://a.test/cutter", Duration::from_secs(60))
			.await
			.unwrap()
			.unwrap();
		assert_eq!(stored.source.title, "Cutter contract awarded");

		// The run is on the watch, so it is no longer due, and the next run is not new.
		let named = store.watch_named("coastguard").await.unwrap().unwrap();
		assert!(!named.last_run.is_empty());
		assert!(!is_due(&named, NOW));
		assert!(is_due(&named, NOW + 16 * 60));
		let ran = run_one(
			&named,
			&store,
			&search::Endpoints::live(),
			&Keys::default(),
			NOW + 60,
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			ran.text.contains(" · 0 new of 2 in the feed · "),
			"{}",
			ran.text
		);
		assert!(!ran.noteworthy);
		reset_for_tests();
	}

	#[tokio::test]
	async fn a_watch_that_stays_silent_says_which_one() {
		let _turn = turn();
		let store = opened().await;
		store
			.add_watch("coastguard", WatchKind::Feed, "https://a.test/rss", "", 15)
			.await
			.unwrap();
		let named = store.watch_named("coastguard").await.unwrap().unwrap();
		let said = run_one(
			&named,
			&store,
			&search::Endpoints::live(),
			&Keys::default(),
			NOW,
		)
		.await
		.expect_err("refused")
		.to_string();
		assert!(
			said.starts_with("watch coastguard stayed silent:"),
			"{said}"
		);
		reset_for_tests();
	}

	#[tokio::test]
	async fn a_page_run_says_what_changed_and_no_change_when_it_has_not() {
		let _turn = turn();
		let pages = Arc::new(std::sync::Mutex::new(Vec::from([
			"<html><head><title>Plans</title></head><body><main><p>A plan lists each \
			 discipline.</p></main></body></html>"
				.to_string(),
			"<html><head><title>Plans</title></head><body><main><p>A plan lists each \
			 discipline and its cost.</p></main></body></html>"
				.to_string(),
		])));
		let served = Arc::clone(&pages);
		let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
		let base = format!("http://{}", listener.local_addr().unwrap());
		std::thread::spawn(move || {
			// The first request shows the page as it was; the rest show it as it changed, which
			// is what the run after the change reads.
			for (count, stream) in listener.incoming().enumerate() {
				let Ok(mut stream) = stream else {
					break;
				};
				let mut buffer = [0; 2048];
				let _ = stream.read(&mut buffer);
				let body = served.lock().unwrap()[if count == 0 { 0 } else { 1 }].clone();
				let _ = write!(
					stream,
					"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
					body.len()
				);
			}
		});
		let url = format!("{base}/plan");
		let store = opened().await;
		store
			.add_watch("plans", WatchKind::Page, &url, "", 15)
			.await
			.unwrap();
		let named = store.watch_named("plans").await.unwrap().unwrap();
		let ran = run_one(
			&named,
			&store,
			&search::Endpoints::live(),
			&Keys::default(),
			NOW,
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			ran.text.contains(
				"first run: the page as it is now is what later runs are compared with"
			),
			"{}",
			ran.text
		);
		assert!(ran.text.contains("kept as [S1]"), "{}", ran.text);

		// The page answers with its changed body from here on.
		{
			let mut held = pages.lock().unwrap();
			held[0] = held[1].clone();
		}
		let named = store.watch_named("plans").await.unwrap().unwrap();
		let ran = run_one(
			&named,
			&store,
			&search::Endpoints::live(),
			&Keys::default(),
			NOW + 60,
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(ran.text.contains(" · changed · asked "), "{}", ran.text);
		assert!(ran.text.contains("kept as [S2]"), "{}", ran.text);
		assert!(
			ran.text
				.contains("now: A plan lists each discipline and its cost."),
			"{}",
			ran.text
		);
		assert!(ran.noteworthy);

		// And with nothing changed again, no card.
		let named = store.watch_named("plans").await.unwrap().unwrap();
		let ran = run_one(
			&named,
			&store,
			&search::Endpoints::live(),
			&Keys::default(),
			NOW + 120,
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			ran.text
				.contains("no change from the run of 2026-12-06T02:04:00Z"),
			"{}",
			ran.text
		);
		assert!(!ran.noteworthy);
		reset_for_tests();
	}

	#[test]
	fn the_volume_line_counts_by_the_day_and_says_what_is_undated() {
		let hits = vec![
			search::Hit {
				title: "a".into(),
				url: "https://a.test/1".into(),
				snippet: String::new(),
				date: "2026-12-04T10:00:00Z".into(),
			},
			search::Hit {
				title: "b".into(),
				url: "https://a.test/2".into(),
				snippet: String::new(),
				date: "2026-12-04T11:00:00Z".into(),
			},
			search::Hit {
				title: "c".into(),
				url: "https://a.test/3".into(),
				snippet: String::new(),
				date: "2026-12-05T09:30:00Z".into(),
			},
			search::Hit {
				title: "d".into(),
				url: "https://a.test/4".into(),
				snippet: String::new(),
				date: String::new(),
			},
		];
		assert_eq!(
			volume_line(&hits),
			"4 articles matched, 3 dated: 2026-12-04 ×2, 2026-12-05 ×1"
		);
		assert_eq!(volume_line(&[]), "0 articles matched, none of them dated");
	}

	#[test]
	fn changed_lines_name_where_two_texts_part() {
		assert_eq!(
			changed_lines("one\ntwo\nthree", "one\ntwo\nthree"),
			vec!["the words moved without a line to point at"]
		);
		let changed = changed_lines("one\ntwo\nthree\nfour", "one\ntwo\nTHREE\nfour");
		assert_eq!(changed.len(), 2, "{changed:?}");
		assert!(changed[0].starts_with("was: three"), "{changed:?}");
		assert!(changed[1].starts_with("now: THREE"), "{changed:?}");
	}

	#[test]
	fn the_due_arithmetic_runs_a_watch_when_its_interval_has_passed() {
		let never = feed_watch(1, "https://a.test/rss", "");
		assert!(is_due(&never, NOW), "a watch that never ran is due");
		assert_eq!(when_due(&never, NOW), "not run yet");
		let mut ran = feed_watch(1, "https://a.test/rss", "2026-12-06T02:00:00Z");
		assert!(!is_due(&ran, NOW), "three minutes of fifteen have passed");
		assert_eq!(when_due(&ran, NOW), "next run in 12 minutes");
		assert!(is_due(&ran, NOW + 12 * 60));
		assert_eq!(when_due(&ran, NOW + 12 * 60), "due now");
		// An interval of zero minutes from a hand-edited file is one, so a watch cannot spin.
		ran.interval_minutes = 0;
		assert_eq!(
			due_at(&ran, NOW),
			dates::unix("2026-12-06T02:00:00Z").unwrap() + 60
		);
	}

	#[tokio::test]
	async fn what_a_watch_cannot_be_named_or_asked_is_said_before_anything_is_kept() {
		let _turn = turn();
		let store = opened().await;
		let mut bad_site = watch_args("add", "x", "gdelt", "drones");
		bad_site.site = Some("https://bad".to_string());
		let mut minutes = watch_args("add", "x", "feed", "https://a.test/rss");
		minutes.interval_minutes = Some(0);
		let mut asked = watch_args("add", "filtered", "gdelt", "drones");
		asked.ask = Some(true);
		for (args, wanted) in [
			(
				watch_args("add", "", "feed", "https://a.test/rss"),
				"a watch needs a name",
			),
			(
				watch_args("add", "x", "person", "someone"),
				"kind is feed, page, search or gdelt",
			),
			(
				watch_args("add", "x", "feed", "file:///etc/passwd"),
				"a feed watch needs an http address",
			),
			(
				watch_args("add", "x", "search", "   "),
				"a search watch needs words to ask",
			),
			(bad_site, "a site is a domain"),
			(minutes, "interval_minutes is 1..=1440, not 0"),
			(asked, "ask is left for a later step"),
		] {
			let said = add_in(&args, &store)
				.await
				.expect_err("refused")
				.to_string();
			assert!(said.contains(wanted), "{wanted:?} against {said}");
		}
		store
			.add_watch("taken", WatchKind::Feed, "https://a.test/rss", "", 15)
			.await
			.unwrap();
		assert!(
			add_in(
				&watch_args("add", "taken", "feed", "https://b.test/rss"),
				&store
			)
			.await
			.expect_err("refused")
			.to_string()
			.contains("a watch named \"taken\" is here already")
		);
		reset_for_tests();
	}

	#[tokio::test]
	async fn a_watch_is_listed_removed_and_run_when_due() {
		let _turn = turn();
		let base = feed_site();
		let store = opened().await;
		let listed = list_text(&store, NOW).await.unwrap();
		assert!(
			listed.starts_with("watch: 0 kept · asked ")
				&& listed.ends_with("none is named here; watch add names one"),
			"{listed}"
		);
		store
			.add_watch(
				"coastguard",
				WatchKind::Feed,
				&format!("{base}/rss"),
				"",
				15,
			)
			.await
			.unwrap();
		let mut slow = watch_args("add", "slow", "feed", &format!("{base}/rss"));
		slow.interval_minutes = Some(60);
		add_in(&slow, &store).await.unwrap();

		let listed = list_text(&store, NOW).await.unwrap();
		assert!(
			listed.contains("1. coastguard · feed · every 15 minutes · not run yet · http"),
			"{listed}"
		);
		assert!(
			listed.contains("2. slow · feed · every 60 minutes"),
			"{listed}"
		);

		// Never-run watches are due: both run against the feed on this machine.
		let ran = run_due(&store, &search::Endpoints::live(), &Keys::default(), NOW).await;
		assert!(ran.text.contains("watch: 2 due · asked"), "{}", ran.text);
		assert!(ran.noteworthy);
		let ran = run_due(
			&store,
			&search::Endpoints::live(),
			&Keys::default(),
			NOW + 60,
		)
		.await;
		assert!(
			ran.text.contains("watch: nothing is due · asked"),
			"{}",
			ran.text
		);
		assert!(!ran.noteworthy);

		let removed = WatchArgs {
			action: "remove".to_string(),
			name: Some("coastguard".to_string()),
			..Default::default()
		};
		assert!(
			remove_in(&removed, &store)
				.await
				.unwrap()
				.contains("removed coastguard, with the items it saw")
		);
		assert!(
			remove_in(&removed, &store)
				.await
				.expect_err("gone")
				.to_string()
				.contains("no watch named coastguard is here")
		);
		reset_for_tests();
	}

	#[tokio::test]
	async fn a_run_by_name_needs_the_watch_and_answers_its_items() {
		let _turn = turn();
		let base = feed_site();
		let store = opened().await;
		let said = run_named(
			&store,
			"missing",
			&search::Endpoints::live(),
			&Keys::default(),
			NOW,
		)
		.await
		.expect_err("no such watch")
		.to_string();
		assert!(
			said.contains("no watch named missing is here; watch list says which are"),
			"{said}"
		);
		store
			.add_watch(
				"coastguard",
				WatchKind::Feed,
				&format!("{base}/rss"),
				"",
				15,
			)
			.await
			.unwrap();
		let ran = run_named(
			&store,
			"coastguard",
			&search::Endpoints::live(),
			&Keys::default(),
			NOW,
		)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
		assert!(
			ran.text.starts_with("watch: coastguard · feed · 2 new"),
			"{}",
			ran.text
		);
		reset_for_tests();
	}

	/// Live smoke, run by hand: `cargo test --locked -- --ignored live_watch_feed`. A feed is
	/// read twice, and the second run says what is new since the first.
	#[tokio::test]
	#[ignore = "makes real network requests"]
	async fn live_watch_feed() {
		let pool = sqlx::sqlite::SqlitePoolOptions::new()
			.max_connections(1)
			.connect("sqlite::memory:")
			.await
			.unwrap();
		sqlx::migrate!().run(&pool).await.unwrap();
		let store = Arc::new(Store::on(pool, "/work/app"));
		store
			.add_watch(
				"bbc",
				WatchKind::Feed,
				"https://feeds.bbci.co.uk/news/world/rss.xml",
				"",
				15,
			)
			.await
			.unwrap();
		let named = store.watch_named("bbc").await.unwrap().unwrap();
		let first = run_one(
			&named,
			&store,
			&search::Endpoints::live(),
			&crate::loop_v1::keys::keys(),
			unix_now(),
		)
		.await
		.map(|ran| ran.text)
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- first run\n{first}");
		let named = store.watch_named("bbc").await.unwrap().unwrap();
		let second = run_one(
			&named,
			&store,
			&search::Endpoints::live(),
			&crate::loop_v1::keys::keys(),
			unix_now(),
		)
		.await
		.map(|ran| ran.text)
		.unwrap_or_else(|error| format!("(not answered) {error}"));
		eprintln!("--- second run\n{second}");
	}
}
