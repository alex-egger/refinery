//! The `ship_track` tool: what was asked of it, which feed answers, and the answer assembled.

use rig::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{Value, json};

use super::super::{DAY, Endpoints, unix_now};
use super::digitraffic::{digitraffic_area, digitraffic_one, digitraffic_track};
use super::openwaters::{openwaters_area, openwaters_one, openwaters_track};
use super::text::{ships_text, track_text};
use super::{Found, Sea, seconds, spelled};
use crate::loop_v1::tools::dates;

/// The largest box asked of a feed, in square degrees: Open Waters' limit for a caller with no
/// token.
const LARGEST_BOX: f64 = 100.0;

const SHIP_HEARD: &str = "what receivers heard, and not a complete picture: a vessel out of range \
                          of every receiver, or with its transponder off, is not in it, and a \
                          vessel last heard at its berth is shown where it stopped";

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ShipTrackArgs {
	/// A box as `minLat,minLon,maxLat,maxLon`, at most 100 square degrees.
	pub bbox: Option<String>,
	/// A vessel's MMSI, nine digits.
	pub mmsi: Option<String>,
	/// How old a position may be: `30m`, `6h` or `7d`, or `all`. Each feed's own rule when omitted.
	pub max_age: Option<String>,
	/// With an `mmsi`: its track over the `span` instead of its last position.
	pub track: Option<bool>,
	/// With `track`: how far back, as `6h` or `3d`. A day when omitted.
	pub span: Option<String>,
	/// `openwaters`, the default, or `digitraffic` for the Baltic.
	pub backend: Option<String>,
}

pub struct ShipTrack;

impl Tool for ShipTrack {
	const NAME: &'static str = "ship_track";
	type Error = ToolExecutionError;
	type Args = ShipTrackArgs;
	type Output = String;

	fn description(&self) -> String {
		"Vessels in a box, one by its MMSI, or one vessel's track, as public AIS receivers reported them: position, speed, course, navigational status, when it was heard, and the feed's attribution. Open Waters answers by default and Digitraffic for the Baltic. What receivers heard, which is not a complete picture."
			.to_string()
	}

	fn parameters(&self) -> Value {
		json!({"type":"object","properties":{
			"bbox":{"type":"string","description":"A box as minLat,minLon,maxLat,maxLon, at most 100 square degrees"},
			"mmsi":{"type":"string","description":"A vessel's MMSI, nine digits"},
			"max_age":{"type":"string","description":"How old a position may be, as 30m, 6h or 7d, or all; each feed's own rule when omitted"},
			"track":{"type":"boolean","description":"With an mmsi: its track over the span instead of its last position"},
			"span":{"type":"string","description":"With track: how far back, as 6h or 3d; a day when omitted"},
			"backend":{"type":"string","description":"openwaters, the default, or digitraffic for the Baltic"}
		}})
	}

	async fn call(
		&self,
		_ctx: &mut ToolContext,
		args: Self::Args,
	) -> Result<String, Self::Error> {
		ship_track_in(&args, &Endpoints::live(), unix_now()).await
	}
}

/// What is asked of an AIS feed.
#[derive(Debug, Clone)]
enum Ask {
	Area(Sea),
	/// One vessel, and when a track is wanted, how many seconds of it.
	One {
		mmsi: String,
		track: Option<i64>,
	},
}

impl Ask {
	fn said(&self) -> String {
		match self {
			Self::Area(sea) => format!("box {}", sea.asked),
			Self::One {
				mmsi,
				track: Some(seconds),
			} => format!("track of MMSI {mmsi} over the last {}", spelled(*seconds)),
			Self::One {
				mmsi, track: None, ..
			} => format!("MMSI {mmsi}"),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SeaFeed {
	OpenWaters,
	Digitraffic,
}

impl SeaFeed {
	fn name(self) -> &'static str {
		match self {
			Self::OpenWaters => "Open Waters AIS",
			Self::Digitraffic => "Digitraffic, Fintraffic's feed for the Baltic",
		}
	}

	/// What the feed asks of whoever uses it.
	fn terms(self) -> &'static str {
		match self {
			Self::OpenWaters => {
				"Open Waters AIS (https://openwaters.io/ais/), which asks for the attribution \
				 above to travel with its data"
			}
			Self::Digitraffic => {
				"Digitraffic by Fintraffic (https://www.digitraffic.fi/en/marine-traffic/), \
				 its data under CC BY 4.0"
			}
		}
	}
}

/// What was asked, and the oldest position wanted: `None` for each feed's own rule, and
/// [`i64::MAX`] for `all`.
fn ask(args: &ShipTrackArgs) -> Result<(Ask, Option<i64>), ToolExecutionError> {
	let say = |what: &str| ToolExecutionError::other(what.to_string());
	let area = args
		.bbox
		.as_deref()
		.is_some_and(|text| !text.trim().is_empty());
	let one = args
		.mmsi
		.as_deref()
		.is_some_and(|text| !text.trim().is_empty());
	match (area, one) {
		(true, true) => return Err(say("ask for a box (bbox) or an mmsi, not both")),
		(false, false) => {
			return Err(say(
				"give a box (bbox, as minLat,minLon,maxLat,maxLon) or an mmsi",
			));
		}
		_ => {}
	}
	let max_age =
		match args.max_age.as_deref().map(str::trim) {
			Some("") | None => None,
			Some("all") => Some(i64::MAX),
			Some(text) => Some(seconds(text).filter(|seconds| *seconds > 0).ok_or_else(
				|| {
					ToolExecutionError::other(format!(
						"max_age is a number with s, m, h or d after it, as 30m or 6h, or all, not \
				 {text:?}"
					))
				},
			)?),
		};
	if args.track.unwrap_or(false) && !one {
		return Err(say("track needs an mmsi"));
	}
	if area {
		let asked = args.bbox.as_deref().unwrap_or_default().replace(' ', "");
		let bounds: Vec<f64> = asked
			.split(',')
			.map(|bound| bound.parse().ok())
			.collect::<Option<Vec<f64>>>()
			.ok_or_else(|| say("bbox is four numbers, minLat,minLon,maxLat,maxLon"))?;
		let [south, west, north, east] = bounds[..] else {
			return Err(say("bbox is four numbers, minLat,minLon,maxLat,maxLon"));
		};
		if !(-90.0..=90.0).contains(&south)
			|| !(-90.0..=90.0).contains(&north)
			|| !(-180.0..=180.0).contains(&west)
			|| !(-180.0..=180.0).contains(&east)
			|| south >= north
			|| west >= east
		{
			return Err(say(
				"bbox is minLat,minLon,maxLat,maxLon, each latitude in -90..=90 and each \
				 longitude in -180..=180, with the low bounds first",
			));
		}
		let sea = Sea {
			south,
			west,
			north,
			east,
			asked,
		};
		if sea.degrees() > LARGEST_BOX {
			return Err(ToolExecutionError::other(format!(
				"a box is at most {LARGEST_BOX} square degrees, and this one is {}",
				sea.degrees()
			)));
		}
		return Ok((Ask::Area(sea), max_age));
	}
	let mmsi = args.mmsi.as_deref().unwrap_or_default().trim();
	if mmsi.len() != 9 || !mmsi.bytes().all(|byte| byte.is_ascii_digit()) {
		return Err(ToolExecutionError::other(format!(
			"mmsi is nine digits, as 367792310, not {mmsi:?}"
		)));
	}
	let track = if args.track.unwrap_or(false) {
		let span = match args.span.as_deref().map(str::trim) {
			Some("") | None => DAY,
			Some(text) => seconds(text)
				.filter(|seconds| (60..=366 * DAY).contains(seconds))
				.ok_or_else(|| {
					ToolExecutionError::other(format!(
						"span is a number of minutes, hours or days from one minute to 366 days, \
						 as 6h or 3d, not {text:?}"
					))
				})?,
		};
		Some(span)
	} else {
		if args
			.span
			.as_deref()
			.is_some_and(|text| !text.trim().is_empty())
		{
			return Err(say("span needs track: true"));
		}
		None
	};
	Ok((
		Ask::One {
			mmsi: mmsi.to_string(),
			track,
		},
		max_age,
	))
}

fn sea_feed(args: &ShipTrackArgs) -> Result<SeaFeed, ToolExecutionError> {
	let named = args
		.backend
		.as_deref()
		.map(str::trim)
		.unwrap_or_default()
		.to_ascii_lowercase();
	match named.as_str() {
		"" | "auto" | "openwaters" | "open_waters" => Ok(SeaFeed::OpenWaters),
		"digitraffic" => Ok(SeaFeed::Digitraffic),
		other => Err(ToolExecutionError::other(format!(
			"backend is openwaters or digitraffic, not {other:?}"
		))),
	}
}

pub(crate) async fn ship_track_in(
	args: &ShipTrackArgs,
	endpoints: &Endpoints,
	now: i64,
) -> Result<String, ToolExecutionError> {
	let (ask, max_age) = ask(args)?;
	let feed = sea_feed(args)?;
	let found = match (feed, &ask) {
		(SeaFeed::OpenWaters, Ask::Area(sea)) => {
			openwaters_area(endpoints, sea, max_age_text(args)).await?
		}
		(SeaFeed::OpenWaters, Ask::One { mmsi, track: None }) => {
			openwaters_one(endpoints, mmsi).await?
		}
		(
			SeaFeed::OpenWaters,
			Ask::One {
				mmsi,
				track: Some(span),
			},
		) => openwaters_track(endpoints, mmsi, *span, now).await?,
		(SeaFeed::Digitraffic, Ask::Area(sea)) => {
			digitraffic_area(endpoints, sea, max_age, now).await?
		}
		(SeaFeed::Digitraffic, Ask::One { mmsi, track: None }) => {
			digitraffic_one(endpoints, mmsi, now).await?
		}
		(
			SeaFeed::Digitraffic,
			Ask::One {
				mmsi,
				track: Some(span),
			},
		) => digitraffic_track(endpoints, mmsi, *span, now).await?,
	};
	let area = matches!(ask, Ask::Area(_));
	let mut out = format!(
		"ship_track: {} · {} · asked {}\n",
		ask.said(),
		feed.name(),
		dates::stamp(now)
	);
	match &found {
		Found::Ships {
			ships,
			attribution,
			within,
		} => {
			out.push_str(&ships_text(ships, now, area, within.as_deref()));
			credit(&mut out, attribution);
		}
		Found::Track {
			name,
			points,
			attribution,
			note,
		} => {
			let Ask::One { mmsi, .. } = &ask else {
				unreachable!("a track is asked of one vessel")
			};
			out.push_str(&track_text(name, mmsi, points, note.as_deref()));
			credit(&mut out, attribution);
		}
	}
	out.push_str(SHIP_HEARD);
	out.push('\n');
	out.push_str(feed.terms());
	Ok(out)
}

fn credit(out: &mut String, attribution: &[String]) {
	if !attribution.is_empty() {
		out.push_str(&format!("attribution: {}\n", attribution.join("; ")));
	}
}

fn max_age_text(args: &ShipTrackArgs) -> Option<&str> {
	args.max_age
		.as_deref()
		.map(str::trim)
		.filter(|text| !text.is_empty())
}
