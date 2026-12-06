//! Tests for the `ship_track` tool and both sea feeds, against a stand-in HTTP server.

use super::super::tests::{NOW, STAMP, asked, at};
use super::super::{Endpoints, unix_now};
use super::tool::{ShipTrackArgs, ship_track_in};
use crate::loop_v1::tools::http::standin;
use std::time::Instant;

const SHIPS: &str = r#"{"type":"FeatureCollection","features":[
{"type":"Feature","id":367000001,"geometry":{"type":"Point","coordinates":[-95.07924,29.76755166666667]},"properties":{"callsign":"WDJ0001","cog":207.5,"destination":"US^077N>0N7K","draught":3,"flag":"US","heading":215,"kind":"vessel","length":117,"mmsi":367000001,"name":"TEST TUG","nav_status":12,"seen":"2026-12-06T01:59:46Z","sog":6.2,"type":52}},
{"type":"Feature","id":367000002,"geometry":{"type":"Point","coordinates":[-95.13401166666667,29.73063]},"properties":{"callsign":"V7B0002","cog":152.8,"flag":"MH","heading":53,"kind":"vessel","length":183,"mmsi":367000002,"name":"TEST TANKER","nav_status":5,"seen":"2026-12-06T01:58:00Z","sog":0,"type":89}},
{"type":"Feature","id":990000003,"geometry":{"type":"Point","coordinates":[-95.2,29.8]},"properties":{"kind":"aton","mmsi":990000003,"name":"TEST BUOY","seen":"2025-12-01T00:00:00Z"}}
],"attribution":{"aisstream":"Open Waters AIS (https://openwaters.io/ais/). aisstream.io","aishub":"Open Waters AIS (https://openwaters.io/ais/). AISHub (https://www.aishub.net)"}}"#;

const TRACK: &str = r#"{"type":"Feature","id":367000001,"geometry":{"type":"LineString","coordinates":[[-95.05,29.70],[-95.10,29.80],[-95.15,29.90]]},"properties":{"breaks":[],"cog":[323.8,200.0,202.7],"from":"2026-12-05T20:10:00Z","heading":[332,210,209],"interval":0,"mmsi":367000001,"name":"TEST TUG","nav_status":[12,12,12],"points":3,"simplified":true,"sog":[7.8,7.0,5.9],"times":["2026-12-05T20:10:04Z","2026-12-06T00:00:00Z","2026-12-06T02:09:47Z"],"to":"2026-12-06T02:13:07Z","tolerance_m":15,"truncated":false},"attribution":{"aishub":"Open Waters AIS (https://openwaters.io/ais/)"}}"#;

fn box_args(backend: Option<&str>, max_age: Option<&str>) -> ShipTrackArgs {
	ShipTrackArgs {
		bbox: Some("29.65,-95.15,29.95,-94.75".to_string()),
		mmsi: None,
		max_age: max_age.map(str::to_string),
		track: None,
		span: None,
		backend: backend.map(str::to_string),
	}
}

#[tokio::test]
async fn vessels_in_a_box_are_read_from_open_waters_with_its_attribution() {
	let (base, seen) = standin::serve(vec![
		standin::route("/vessels", 200, "application/json", SHIPS),
		standin::route("/vessels/367000001/track", 200, "application/json", TRACK),
	]);
	let endpoints = at(&base);
	let out = ship_track_in(&box_args(None, Some("6h")), &endpoints, NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!("ship_track: box 29.65,-95.15,29.95,-94.75 · Open Waters AIS · asked {STAMP}")
	);
	// The one under way comes first, whatever the feed's order.
	assert_eq!(
		lines[1],
		"3 vessels heard in the box, 1 of them under way; under way first, then newest first"
	);
	assert_eq!(
		lines[2],
		"1. TEST TUG · MMSI 367000001 · tug (type 52) · flag US · 117 m long · 6.2 kt · course \
		 208° · heading 215° · for US^077N>0N7K · draught 3.0 m · 29.7676, -95.0792 · heard \
		 2026-12-06T01:59:46Z (3 min ago)"
	);
	assert_eq!(
		lines[3],
		"2. TEST TANKER · MMSI 367000002 · cargo (type 89) · flag MH · 183 m long · 0.0 kt · \
		 course 153° · heading 53° · moored · 29.7306, -95.1340 · heard 2026-12-06T01:58:00Z \
		 (5 min ago)"
	);
	assert_eq!(
		lines[4],
		"3. TEST BUOY · MMSI 990000003 · aid to navigation · 29.8000, -95.2000 · heard \
		 2025-12-01T00:00:00Z (370 d ago)"
	);
	assert_eq!(
		lines[5],
		"attribution: Open Waters AIS (https://openwaters.io/ais/). AISHub \
		 (https://www.aishub.net); Open Waters AIS (https://openwaters.io/ais/). aisstream.io"
	);
	assert!(lines[6].starts_with("what receivers heard"), "{out}");
	assert!(
		lines[7].starts_with("Open Waters AIS (https://openwaters.io/ais/), which asks"),
		"{out}"
	);
	assert_eq!(lines.len(), 8, "{out}");
	let requests = asked(&seen);
	assert!(
		requests[0].starts_with(
			"GET /vessels?bbox=29.65%2C-95.15%2C29.95%2C-94.75&max_age=6h HTTP/1.1 | "
		),
		"{requests:?}"
	);
}

#[tokio::test]
async fn a_vessel_is_found_by_its_mmsi_and_its_track_over_a_span() {
	let (base, seen) = standin::serve(vec![
		standin::route("/vessels", 200, "application/json", SHIPS),
		standin::route("/vessels/367000001/track", 200, "application/json", TRACK),
	]);
	let endpoints = at(&base);
	let one = ShipTrackArgs {
		mmsi: Some("367000001".to_string()),
		..Default::default()
	};
	let out = ship_track_in(&one, &endpoints, NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!("ship_track: MMSI 367000001 · Open Waters AIS · asked {STAMP}")
	);
	assert_eq!(
		lines[1],
		"1. TEST TUG · MMSI 367000001 · tug (type 52) · flag US · 117 m long · 6.2 kt · course 208° · heading 215° · for US^077N>0N7K · draught 3.0 m · 29.7676, -95.0792 · heard 2026-12-06T01:59:46Z (3 min ago)"
	);
	assert!(
		lines[2].starts_with("attribution: Open Waters AIS"),
		"{out}"
	);

	let tracked = ShipTrackArgs {
		mmsi: Some("367000001".to_string()),
		track: Some(true),
		span: Some("6h".to_string()),
		..Default::default()
	};
	let out = ship_track_in(&tracked, &endpoints, NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!(
			"ship_track: track of MMSI 367000001 over the last 6 h · Open Waters AIS · asked \
			 {STAMP}"
		)
	);
	assert_eq!(
		lines[1],
		"TEST TUG · MMSI 367000001 · 3 positions from 2026-12-05T20:10:04Z to \
		 2026-12-06T02:09:47Z · from 29.7000, -95.0500 to 29.9000, -95.1500 · about 13.1 NM \
		 covered · 5.9 to 7.8 knots"
	);
	assert_eq!(
		lines[2],
		"· 2026-12-05T20:10:04Z · 29.7000, -95.0500 · 7.8 kt · course 324°"
	);
	assert_eq!(
		lines[5],
		"the feed kept the positions that hold the path, at least 15 m off the line through \
		 those it kept"
	);
	let requests = asked(&seen);
	assert!(
		requests[1].starts_with(
			"GET /vessels/367000001/track?from=2026-12-05T20%3A03%3A00Z&limit=1000 HTTP/1.1 | "
		),
		"{requests:?}"
	);
}

const DT_LOCATIONS: &str = r#"{"type":"FeatureCollection","dataUpdatedTime":"2026-12-06T02:02:38Z","features":[
{"mmsi":276000001,"type":"Feature","geometry":{"type":"Point","coordinates":[24.9,60.0]},"properties":{"mmsi":276000001,"sog":9.5,"cog":123.4,"navStat":0,"heading":124,"timestamp":5,"timestampExternal":1796522558000}},
{"mmsi":276000002,"type":"Feature","geometry":{"type":"Point","coordinates":[25.1,60.1]},"properties":{"mmsi":276000002,"sog":0.0,"cog":360.0,"navStat":5,"heading":511,"timestamp":50,"timestampExternal":1796522490000}},
{"mmsi":276000003,"type":"Feature","geometry":{"type":"Point","coordinates":[18.038917,59.322338]},"properties":{"mmsi":276000003,"sog":0.0,"cog":41.9,"navStat":5,"timestamp":5,"timestampExternal":1796522558000}},
{"mmsi":276000004,"type":"Feature","geometry":{"type":"Point","coordinates":[25.0,60.0]},"properties":{"mmsi":276000004,"sog":0.0,"cog":360.0,"navStat":5,"timestamp":5,"timestampExternal":1796493780000}}
]}"#;

const DT_NAMES: &str = r#"[{"callSign":"ES0001","destination":"EE HUN","draught":15,"imo":0,"mmsi":276000001,"name":"TEST SHIP ONE","shipType":70},{"callSign":"FI0002","destination":"","draught":0,"mmsi":276000002,"name":"TEST SHIP TWO","shipType":37}]"#;

fn baltic(backend: Option<&str>, max_age: Option<&str>) -> ShipTrackArgs {
	ShipTrackArgs {
		bbox: Some("59.9,24.8,60.2,25.2".to_string()),
		mmsi: None,
		max_age: max_age.map(str::to_string),
		track: None,
		span: None,
		backend: backend.map(str::to_string),
	}
}

#[tokio::test]
async fn digitraffic_is_asked_for_a_circle_and_the_answer_is_cut_to_the_box() {
	let (base, seen) = standin::serve(vec![
		standin::route("/locations", 200, "application/json", DT_LOCATIONS),
		standin::route("/vessels", 200, "application/json", DT_NAMES),
	]);
	let endpoints = at(&base);
	let out = ship_track_in(&baltic(Some("digitraffic"), None), &endpoints, NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!(
			"ship_track: box 59.9,24.8,60.2,25.2 · Digitraffic, Fintraffic's feed for the \
			 Baltic · asked {STAMP}"
		)
	);
	// The third report lies outside the box and the fourth is eight hours old.
	assert_eq!(
		lines[1],
		"2 vessels heard in the box in the last 30 min, 1 of them under way; under way first, \
		 then newest first"
	);
	assert_eq!(
		lines[2],
		"1. TEST SHIP ONE · MMSI 276000001 · tanker (type 70) · 9.5 kt · course 123° · heading \
		 124° · under way using engine · for EE HUN · draught 15.0 m · 60.0000, 24.9000 · heard \
		 2026-12-06T02:02:38Z (22 s ago)"
	);
	assert_eq!(
		lines[3],
		"2. TEST SHIP TWO · MMSI 276000002 · pleasure craft (type 37) · 0.0 kt · moored · \
		 60.1000, 25.1000 · heard 2026-12-06T02:01:30Z (1 min ago)"
	);
	assert!(lines[4].starts_with("what receivers heard"), "{out}");
	assert!(
		lines[5].starts_with(
			"Digitraffic by Fintraffic (https://www.digitraffic.fi/en/marine-traffic/)"
		),
		"{out}"
	);
	assert_eq!(lines.len(), 6, "{out}");
	let requests = asked(&seen);
	assert!(
		requests[0].starts_with(
			"GET /locations?latitude=60.0500&longitude=25.0000&radius=20.5 HTTP/1.1 | "
		) && requests[0]
			.contains("digitraffic-user: refinery/1 (an open-source agent harness)"),
		"{requests:?}"
	);
	assert!(
		requests[1].starts_with("GET /vessels HTTP/1.1 | "),
		"{requests:?}"
	);

	// A longer age keeps the old report, and `all` keeps every one in the box.
	let out = ship_track_in(&baltic(Some("digitraffic"), Some("12h")), &endpoints, NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.contains("3 vessels heard in the box in the last 12 h, 1 of them under way")
			&& out.contains(
				"3. (no name) · MMSI 276000004 · 0.0 kt · moored · 60.0000, 25.0000 · heard \
				 2026-12-05T18:03:00Z (8 h ago)",
			),
		"{out}"
	);
}

#[tokio::test]
async fn a_vessel_and_its_track_on_digitraffic() {
	let (base, seen) = standin::serve(vec![
		standin::route("/locations", 200, "application/json", DT_LOCATIONS),
		standin::route(
			"/vessels/276000001",
			200,
			"application/json",
			r#"{"callSign":"ES0001","destination":"EE HUN","draught":15,"imo":0,"mmsi":276000001,"name":"TEST SHIP ONE","shipType":70}"#,
		),
	]);
	let endpoints = at(&base);
	let one = ShipTrackArgs {
		mmsi: Some("276000001".to_string()),
		backend: Some("digitraffic".to_string()),
		..Default::default()
	};
	let out = ship_track_in(&one, &endpoints, NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!(
			"ship_track: MMSI 276000001 · Digitraffic, Fintraffic's feed for the Baltic · \
			 asked {STAMP}"
		)
	);
	// Its own record names it; the other vessels in the feed's answer are not shown.
	assert_eq!(
		lines[1],
		"1. TEST SHIP ONE · MMSI 276000001 · tanker (type 70) · 9.5 kt · course 123° · heading \
		 124° · under way using engine · for EE HUN · draught 15.0 m · 60.0000, 24.9000 · heard \
		 2026-12-06T02:02:38Z (22 s ago)"
	);
	assert!(lines[2].starts_with("what receivers heard"), "{out}");

	// A track of three days is a day on Digitraffic, and the answer says so.
	let tracked = ShipTrackArgs {
		mmsi: Some("276000001".to_string()),
		backend: Some("digitraffic".to_string()),
		track: Some(true),
		span: Some("3d".to_string()),
		..Default::default()
	};
	let out = ship_track_in(&tracked, &endpoints, NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!(
			"ship_track: track of MMSI 276000001 over the last 3 d · Digitraffic, Fintraffic's \
			 feed for the Baltic · asked {STAMP}"
		)
	);
	assert!(
		lines[1].starts_with("TEST SHIP ONE · MMSI 276000001 · 1 position from "),
		"{out}"
	);
	assert_eq!(
		lines[3],
		"Digitraffic is asked for a day at most, whatever longer span was asked of it"
	);
	let requests = asked(&seen);
	assert!(
		requests[0]
			.starts_with("GET /locations?mmsi=276000001&from=1796436180000 HTTP/1.1 | ")
			&& requests[2].starts_with(
				"GET /locations?mmsi=276000001&from=1796436180000&to=1796522580000 HTTP/1.1 | "
			),
		"{requests:?}"
	);
}

#[tokio::test]
async fn what_a_ship_feed_cannot_be_asked_is_said_before_anything_is_sent() {
	let errors = [
		(ShipTrackArgs::default(), "give a box (bbox"),
		(
			ShipTrackArgs {
				bbox: Some("29.65,-95.15,29.95,-94.75".to_string()),
				track: Some(true),
				..Default::default()
			},
			"track needs an mmsi",
		),
		(
			ShipTrackArgs {
				bbox: Some("29.65,-95.15,29.95,-94.75".to_string()),
				mmsi: Some("367792310".to_string()),
				..Default::default()
			},
			"ask for a box (bbox) or an mmsi, not both",
		),
		(
			ShipTrackArgs {
				bbox: Some("29.65,-95.15".to_string()),
				..Default::default()
			},
			"bbox is four numbers",
		),
		(
			ShipTrackArgs {
				bbox: Some("29.95,-94.75,29.65,-95.15".to_string()),
				..Default::default()
			},
			"with the low bounds first",
		),
		(
			ShipTrackArgs {
				bbox: Some("0,0,20,20".to_string()),
				..Default::default()
			},
			"a box is at most 100 square degrees, and this one is 400",
		),
		(
			baltic(None, Some("soon")),
			"max_age is a number with s, m, h or d after it",
		),
		(
			ShipTrackArgs {
				mmsi: Some("36779231".to_string()),
				..Default::default()
			},
			"mmsi is nine digits",
		),
		(
			ShipTrackArgs {
				mmsi: Some("367792310".to_string()),
				track: Some(true),
				span: Some("2w".to_string()),
				..Default::default()
			},
			"span is a number of minutes, hours or days",
		),
		(
			ShipTrackArgs {
				mmsi: Some("367792310".to_string()),
				span: Some("6h".to_string()),
				..Default::default()
			},
			"span needs track: true",
		),
		(
			box_args(Some("marinetraffic"), None),
			"backend is openwaters or digitraffic, not \"marinetraffic\"",
		),
	];
	let endpoints = at("http://127.0.0.1:9");
	for (args, said) in errors {
		let refused = ship_track_in(&args, &endpoints, NOW)
			.await
			.expect_err("refused")
			.to_string();
		assert!(refused.contains(said), "{said:?} against {refused}");
	}
}

/// Live smoke, run by hand, with no key: `cargo test --locked -- --ignored live_ship_track`
#[tokio::test]
#[ignore = "makes real network requests"]
async fn live_ship_track() {
	let endpoints = Endpoints::live();
	// The Houston Ship Channel, and a stretch of the Baltic off Helsinki.
	let started = Instant::now();
	let ships = ship_track_in(&box_args(None, None), &endpoints, unix_now())
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
	eprintln!("--- Open Waters, {:?}\n{ships}", started.elapsed());
	let started = Instant::now();
	let ships = ship_track_in(&baltic(Some("digitraffic"), None), &endpoints, unix_now())
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
	eprintln!("--- Digitraffic, {:?}\n{ships}", started.elapsed());
}
