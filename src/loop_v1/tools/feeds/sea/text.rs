//! The `ship_track` answer as text: a vessel's line, the ships in a box, and a track.

use super::super::{ago, counted, measure, tight};
use super::{MOST_POINTS, Point, UNDER_WAY, Vessel, sample};
use crate::loop_v1::tools::dates;

/// The most vessels one answer lists.
const MOST_VESSELS: usize = 100;

fn push(parts: &mut Vec<String>, words: String) {
	if !words.is_empty() {
		parts.push(words);
	}
}

fn vessel_line(ship: &Vessel, now: i64) -> String {
	let mut parts = vec![
		if ship.name.is_empty() {
			"(no name)".to_string()
		} else {
			ship.name.clone()
		},
		format!("MMSI {}", ship.mmsi),
	];
	push(&mut parts, ship.kind.clone());
	if !ship.flag.is_empty() {
		parts.push(format!("flag {}", ship.flag));
	}
	if let Some(metres) = ship.length_m {
		parts.push(format!("{} m long", metres.round()));
	}
	if let Some(knots) = ship.speed_kt {
		parts.push(format!("{knots:.1} kt"));
	}
	if let Some(course) = ship.course {
		parts.push(format!("course {course:.0}°"));
	}
	if let Some(heading) = ship.heading {
		parts.push(format!("heading {heading:.0}°"));
	}
	push(&mut parts, ship.status.clone());
	if !ship.destination.is_empty() {
		parts.push(format!("for {}", ship.destination));
	}
	if let Some(metres) = ship.draught_m {
		parts.push(format!("draught {metres:.1} m"));
	}
	parts.push(match (ship.lat, ship.lon) {
		(Some(lat), Some(lon)) => format!("{lat:.4}, {lon:.4}"),
		_ => "no position reported".to_string(),
	});
	if let Some(seen) = ship.seen {
		parts.push(format!(
			"heard {}{}",
			dates::stamp(seen),
			ago(now - seen)
				.map(|words| format!(" ({words})"))
				.unwrap_or_default()
		));
	}
	parts.join(" · ")
}

pub(super) fn ships_text(
	ships: &[Vessel],
	now: i64,
	area: bool,
	within: Option<&str>,
) -> String {
	if ships.is_empty() {
		return if area {
			"no vessel heard in the box just now\n".to_string()
		} else {
			"no vessel answered: the feed has not heard that MMSI\n".to_string()
		};
	}
	let mut out = String::new();
	if area {
		let moving = ships
			.iter()
			.filter(|ship| ship.speed_kt.is_some_and(|kn| kn >= UNDER_WAY))
			.count();
		out.push_str(&format!(
			"{} heard in the box{}, {} of them under way; under way first, then newest \
			 first{}\n",
			counted(ships.len(), "vessel", "vessels"),
			match within {
				Some("all") => ", however long ago".to_string(),
				Some(span) => format!(" in the last {span}"),
				None => String::new(),
			},
			moving,
			if ships.len() > MOST_VESSELS {
				format!(", the first {MOST_VESSELS} shown")
			} else {
				String::new()
			}
		));
	}
	for (index, ship) in ships.iter().take(MOST_VESSELS).enumerate() {
		out.push_str(&format!("{}. {}\n", index + 1, vessel_line(ship, now)));
	}
	out
}

pub(super) fn track_text(
	name: &str,
	mmsi: &str,
	points: &[Point],
	note: Option<&str>,
) -> String {
	if points.is_empty() {
		return "no positions heard in that time\n".to_string();
	}
	let (first, last) = (&points[0], &points[points.len() - 1]);
	let covered: f64 = points
		.windows(2)
		.map(|pair| measure(pair[0].lat, pair[0].lon, pair[1].lat, pair[1].lon).0)
		.sum();
	let speeds: Vec<f64> = points.iter().filter_map(|point| point.speed_kt).collect();
	let mut parts = vec![
		if name.is_empty() {
			format!("MMSI {mmsi}")
		} else {
			format!("{name} · MMSI {mmsi}")
		},
		format!(
			"{} from {} to {}",
			counted(points.len(), "position", "positions"),
			dates::stamp(first.seen),
			dates::stamp(last.seen)
		),
		format!(
			"from {:.4}, {:.4} to {:.4}, {:.4}",
			first.lat, first.lon, last.lat, last.lon
		),
		format!("about {} NM covered", tight(covered)),
	];
	if let (Some(low), Some(high)) = (
		speeds.iter().cloned().reduce(f64::min),
		speeds.iter().cloned().reduce(f64::max),
	) {
		parts.push(format!("{} to {} knots", tight(low), tight(high)));
	}
	let mut out = format!("{}\n", parts.join(" · "));
	for point in sample(points, MOST_POINTS) {
		out.push_str(&format!(
			"· {} · {:.4}, {:.4}",
			dates::stamp(point.seen),
			point.lat,
			point.lon
		));
		if let Some(knots) = point.speed_kt {
			out.push_str(&format!(" · {knots:.1} kt"));
		}
		if let Some(course) = point.course {
			out.push_str(&format!(" · course {course:.0}°"));
		}
		out.push('\n');
	}
	if let Some(note) = note {
		out.push_str(note);
		out.push('\n');
	}
	out
}
