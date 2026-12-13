//! The runs: one watch, or every due watch, read again over a feed, a page or a query,
//! and what a run answers. The loop's tick comes through [`run_due_card`].

use std::{
	collections::BTreeMap,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	time::Duration,
};

use rig::tool::ToolExecutionError;

use crate::{dates, rss, search, web};
use refinery_base::dotenv::Keys;
use refinery_memory::{Origin, Seen, Store, Watch, WatchKind, counted};

use super::{is_due, other, unix_now};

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

/// A run of one watch that came to nothing: the source is named, with why it stayed silent.
fn stayed_silent(watch: &Watch, why: impl std::fmt::Display) -> ToolExecutionError {
	other(format!("watch {} stayed silent: {why}", watch.name))
}

/// What a run came back with, and whether anything in it is worth a card: something new, or a
/// source that stayed silent.
#[derive(Debug)]
pub(super) struct Ran {
	pub(super) text: String,
	pub(super) noteworthy: bool,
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
pub(super) async fn run_one(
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
pub(super) fn changed_lines(was: &str, is_now: &str) -> Vec<String> {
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
pub(super) fn volume_line(hits: &[search::Hit]) -> String {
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
pub(super) async fn run_due(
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
pub fn run_due_text<'a>(store: &'a Store) -> refinery_base::BoxedFuture<'a, String> {
	std::boxed::Box::pin(run_due_text_chain(store))
}

async fn run_due_text_chain(store: &Store) -> String {
	run_due(
		store,
		&search::Endpoints::live(),
		&refinery_base::keys::keys(),
		unix_now(),
	)
	.await
	.text
}

/// One watch by name, run now: what `/watch run <name>` shows.
pub fn run_named_text<'a>(
	store: &'a Store,
	name: &'a str,
) -> refinery_base::BoxedFuture<'a, Result<String, ToolExecutionError>> {
	std::boxed::Box::pin(run_named_text_chain(store, name))
}

async fn run_named_text_chain(
	store: &Store,
	name: &str,
) -> Result<String, ToolExecutionError> {
	run_named(
		store,
		name,
		&search::Endpoints::live(),
		&refinery_base::keys::keys(),
		unix_now(),
	)
	.await
	.map(|ran| ran.text)
}

/// One watch by name, run now, with the source of its questions given.
pub(super) async fn run_named(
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
pub fn run_due_card(store: Arc<Store>) -> refinery_base::BoxedFuture<'static, Option<String>> {
	std::boxed::Box::pin(run_due_card_chain(store))
}

async fn run_due_card_chain(store: Arc<Store>) -> Option<String> {
	if RUNNING.swap(true, Ordering::SeqCst) {
		return None;
	}
	let ran = run_due(
		&store,
		&search::Endpoints::live(),
		&refinery_base::keys::keys(),
		unix_now(),
	)
	.await;
	RUNNING.store(false, Ordering::SeqCst);
	ran.noteworthy.then_some(ran.text)
}
