//! Tests for the air feeds.

use super::super::tests::{NOW, STAMP, asked, at};
use super::*;
use crate::loop_v1::tools::http::standin;

fn around(backend: Option<&str>) -> FlightTrackArgs {
	FlightTrackArgs {
		lat: Some(38.95),
		lon: Some(-94.65),
		radius_nm: Some(50.0),
		callsign: None,
		icao24: None,
		backend: backend.map(str::to_string),
	}
}

/// Three aircraft as adsb.fi answered a radius, in the feed's own order.
const ADSBFI: &str = r#"{"ac":[
{"hex":"a1b2c3","type":"adsb_icao","flight":"TEST123 ","r":"N123AB","t":"H25B","desc":"HAWKER BEECHCRAFT Hawker 750/850","dbFlags":8,"alt_baro":38000,"alt_geom":38550,"gs":351.3,"track":186.54,"baro_rate":-64,"squawk":"2471","emergency":"none","category":"A2","lat":39.295166,"lon":-94.734928,"nic":9,"rc":75,"seen_pos":0.347,"messages":66988,"seen":0.0,"rssi":-8.6,"dst":21.119,"dir":349.2},
{"hex":"c3d4e5","flight":"TEST456 ","r":"N456CD","t":"H500","desc":"HUGHES 500","ownOp":"A CITY POLICE DEPARTMENT","alt_baro":1875,"gs":115.7,"track":219.74,"geom_rate":192,"squawk":"0372","emergency":"none","lat":39.076035,"lon":-94.5524,"seen_pos":0.243,"dst":8.833,"dir":12.4},
{"hex":"f6a7b8","flight":"TEST789 ","r":"N789EF","t":"C172","desc":"CESSNA 172","alt_baro":"ground","gs":0.0,"track":0.0,"squawk":"1200","emergency":"none","lat":39.1,"lon":-94.7,"seen_pos":1.2,"dst":2.0,"dir":100.0},
{"hex":"0d0e0f","flight":"EMERG   ","r":"N000XY","t":"TBM9","alt_baro":6500,"gs":180.0,"track":45.0,"squawk":"7700","emergency":"general","seen_pos":40.0}
],"msg":"No error","now":1796522580,"total":4}"#;

const OPENSKY: &str = r#"{"time":1796522580,"states":[
["ac4963","TEST682  ","United States",1796522568,1796522569,-94.4718,38.9404,10363.2,false,208.93,295.68,0,null,10584.18,"7152",false,0,4],
["ac7d90","TEST453 ","United States",null,1796522581,null,null,3154.68,false,161.37,249.08,-2.93,null,3185.16,"4452",false,0,3],
["aa11bb","TEST999 ","United States",1796522595,1796522599,-95.9,39.5,1000,false,100,10,0,null,1000,"1200",false,0,1]
]}"#;

#[tokio::test]
async fn aircraft_around_a_point_are_read_from_adsbfi_nearest_first() {
	let (base, seen) = standin::serve(vec![standin::route(
		"/v3/lat/38.95/lon/-94.65/dist/50",
		200,
		"application/json",
		ADSBFI,
	)]);
	let out = flight_track_in(&around(None), &at(&base), NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!("flight_track: around 38.95, -94.65 within 50 NM · adsb.fi · asked {STAMP}")
	);
	assert_eq!(lines[1], "4 aircraft, nearest first");
	assert_eq!(
		lines[2],
		"1. TEST789 · N789EF · CESSNA 172 · on the ground · 39.1000, -94.7000 · 2 NM at \
		 bearing 100° · reported 1.2 s ago"
	);
	assert_eq!(
		lines[3],
		"2. TEST456 · N456CD · HUGHES 500 · A CITY POLICE DEPARTMENT · 1,875 ft · 116 kt · \
		 track 220° · climbing 192 ft/min · 39.0760, -94.5524 · 8.8 NM at bearing 12° · \
		 reported 0.2 s ago"
	);
	assert_eq!(
		lines[4],
		"3. TEST123 · N123AB · HAWKER BEECHCRAFT Hawker 750/850 · 38,000 ft · 351 kt · track \
		 187° · descending 64 ft/min · 39.2952, -94.7349 · 21.1 NM at bearing 349° · reported \
		 0.3 s ago"
	);
	// One with no position comes last, and its emergency is said.
	assert_eq!(
		lines[5],
		"4. EMERG · N000XY · TBM9 · squawk 7700 · emergency: general · 6,500 ft · 180 kt · track \
		 45° · no position reported"
	);
	assert!(lines[6].starts_with("what receivers heard"), "{out}");
	assert!(
		lines[7].starts_with(
			"adsb.fi open data (https://adsb.fi): for personal, \
			 non-commercial use"
		),
		"{out}"
	);
	assert_eq!(lines.len(), 8, "{out}");
	let requests = asked(&seen);
	assert!(
		requests[0].starts_with("GET /v3/lat/38.95/lon/-94.65/dist/50 HTTP/1.1 | "),
		"{requests:?}"
	);
}

#[tokio::test]
async fn one_aircraft_is_found_by_its_address_or_its_callsign_and_none_is_said() {
	let (base, seen) = standin::serve(vec![
		standin::route("/v2/hex/a1b2c3", 200, "application/json", ADSBFI),
		standin::route(
			"/v2/callsign/NOPE1",
			200,
			"application/json",
			r#"{"ac":[],"msg":"No error","now":1796522580,"total":0}"#,
		),
	]);
	let endpoints = at(&base);
	let by_hex = FlightTrackArgs {
		icao24: Some(" A1B2C3 ".to_string()),
		..Default::default()
	};
	let out = flight_track_in(&by_hex, &endpoints, NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!("flight_track: transponder a1b2c3 · adsb.fi · asked {STAMP}")
	);
	assert_eq!(lines[1], "4 aircraft, nearest first");
	let by_call = FlightTrackArgs {
		callsign: Some("nope1".to_string()),
		..Default::default()
	};
	let out = flight_track_in(&by_call, &endpoints, NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	assert!(
		out.contains(
			"flight_track: callsign NOPE1 · adsb.fi · asked {STAMP}\nno aircraft answered \
			 callsign NOPE1 just now: it may be out of range of adsb.fi's receivers, or not \
			 one the feed has heard\n"
				.replace("{STAMP}", STAMP)
				.as_str()
		) && out.ends_with("asks to be cited"),
		"{out}"
	);
	let requests = asked(&seen);
	assert!(
		requests[0].starts_with("GET /v2/hex/a1b2c3 HTTP/1.1 | ")
			&& requests[1].starts_with("GET /v2/callsign/NOPE1 HTTP/1.1 | "),
		"{requests:?}"
	);
}

#[tokio::test]
async fn opensky_is_asked_for_a_box_around_the_point_and_its_units_are_read() {
	let (base, seen) = standin::serve(vec![
		standin::route("/states/all", 200, "application/json", OPENSKY)
			.with_header("x-rate-limit-remaining", "396"),
	]);
	let out = flight_track_in(&around(Some("OpenSky")), &at(&base), NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	let lines: Vec<&str> = out.lines().collect();
	assert_eq!(
		lines[0],
		format!("flight_track: around 38.95, -94.65 within 50 NM · OpenSky · asked {STAMP}")
	);
	// The third state is farther from the point than the radius asked for.
	assert_eq!(lines[1], "2 aircraft, nearest first");
	assert_eq!(
		lines[2],
		"1. TEST682 · large (category 4) · 34,000 ft · 406 kt · track 296° · 38.9404, \
		 -94.4718 · 8.3 NM at bearing 94° · reported 12 s ago"
	);
	assert_eq!(
		lines[3],
		"2. TEST453 · small (category 3) · 10,350 ft · 314 kt · track 249° · descending 577 \
		 ft/min · no position reported"
	);
	assert!(
		out.ends_with("allows 400 credits' worth of requests a day, 396 of them left"),
		"{out}"
	);
	let requests = asked(&seen);
	assert!(
		requests[0].starts_with(
			"GET /states/all?extended=1&lamin=38.1167&lomin=-95.7215&lamax=39.7833&\
			 lomax=-93.5785 HTTP/1.1 | "
		),
		"{requests:?}"
	);

	// One aircraft by its address, and no box.
	let (base, seen) = standin::serve(vec![standin::route(
		"/states/all",
		200,
		"application/json",
		OPENSKY,
	)]);
	let by_hex = FlightTrackArgs {
		icao24: Some("ac4963".to_string()),
		backend: Some("opensky".to_string()),
		..Default::default()
	};
	let out = flight_track_in(&by_hex, &at(&base), NOW)
		.await
		.unwrap_or_else(|error| panic!("{error}"));
	// With no point there is no distance to measure, and no radius to cut by.
	assert!(
		out.contains(
			"3 aircraft, nearest first\n1. TEST682 · large (category 4) · 34,000 ft · \
					  406 kt · track 296° · 38.9404, -94.4718 · reported 12 s ago\n"
		),
		"{out}"
	);
	assert!(
		asked(&seen)[0].starts_with("GET /states/all?extended=1&icao24=ac4963 HTTP/1.1 | "),
		"{:?}",
		asked(&seen)
	);
}

#[tokio::test]
async fn what_a_flight_feed_cannot_be_asked_is_said_before_anything_is_sent() {
	let errors = [
		(
			FlightTrackArgs::default(),
			"give a point (lat with lon), a callsign or an icao24",
		),
		(
			FlightTrackArgs {
				lat: Some(38.95),
				..Default::default()
			},
			"a point needs both lat and lon",
		),
		(
			FlightTrackArgs {
				lat: Some(95.0),
				lon: Some(0.0),
				..Default::default()
			},
			"lat is -90..=90 and lon is -180..=180, not 95, 0",
		),
		(
			around(Some("flightradar")),
			"backend is adsbfi or opensky, not \"flightradar\"",
		),
		(
			FlightTrackArgs {
				lat: Some(38.95),
				lon: Some(-94.65),
				callsign: Some("DAL682".to_string()),
				..Default::default()
			},
			"not two of them",
		),
		(
			FlightTrackArgs {
				radius_nm: Some(300.0),
				lat: Some(38.95),
				lon: Some(-94.65),
				..Default::default()
			},
			"radius_nm is 1..=250, not 300",
		),
		(
			FlightTrackArgs {
				icao24: Some("a1b2".to_string()),
				..Default::default()
			},
			"icao24 is six hex digits, as a9336d, not \"a1b2\"",
		),
		(
			FlightTrackArgs {
				callsign: Some("DAL 682; drop".to_string()),
				..Default::default()
			},
			"callsign is letters and digits, as DAL682, not \"DAL 682; drop\"",
		),
		(
			FlightTrackArgs {
				callsign: Some("DAL682".to_string()),
				backend: Some("opensky".to_string()),
				..Default::default()
			},
			"OpenSky has no search by callsign",
		),
		(
			FlightTrackArgs {
				lat: Some(89.9),
				lon: Some(0.0),
				backend: Some("opensky".to_string()),
				..Default::default()
			},
			"this radius reaches past a pole",
		),
	];
	// Nothing is sent: no stand-in is running, so a request would fail another way.
	let endpoints = at("http://127.0.0.1:9");
	for (args, said) in errors {
		let refused = flight_track_in(&args, &endpoints, NOW)
			.await
			.expect_err("refused")
			.to_string();
		assert!(refused.contains(said), "{said:?} against {refused}");
	}
	let limited = standin::serve(vec![standin::route(
		"/states/all",
		429,
		"application/json",
		"{}",
	)]);
	let refused = flight_track_in(&around(Some("opensky")), &at(&limited.0), NOW)
		.await
		.expect_err("limited")
		.to_string();
	assert!(
		refused.contains(
			"OpenSky is limiting this address: with no account it allows 400 \
						  credits' worth of requests a day"
		),
		"{refused}"
	);
}

#[tokio::test]
async fn adsbfi_is_asked_no_faster_than_it_allows() {
	let (base, seen) = standin::serve(vec![standin::route(
		"/v2/hex/a1b2c3",
		200,
		"application/json",
		ADSBFI,
	)]);
	let endpoints = Endpoints {
		adsb_pause: Duration::from_millis(300),
		..at(&base)
	};
	let by_hex = FlightTrackArgs {
		icao24: Some("a1b2c3".to_string()),
		..Default::default()
	};
	let started = Instant::now();
	for _ in 0..2 {
		let _ = flight_track_in(&by_hex, &endpoints, NOW).await;
	}
	assert!(
		started.elapsed() >= endpoints.adsb_pause,
		"{:?}",
		started.elapsed()
	);
	assert_eq!(asked(&seen).len(), 2);
}

/// Live smoke, run by hand, with no key: `cargo test --locked -- --ignored live_flight_track`
#[tokio::test]
#[ignore = "makes real network requests"]
async fn live_flight_track() {
	let endpoints = Endpoints::live();
	let started = Instant::now();
	let planes = flight_track_in(&around(None), &endpoints, unix_now())
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
	eprintln!("--- adsb.fi, {:?}\n{planes}", started.elapsed());
	let started = Instant::now();
	let planes = flight_track_in(&around(Some("opensky")), &endpoints, unix_now())
		.await
		.unwrap_or_else(|error| format!("(not answered) {error}"));
	eprintln!("--- OpenSky, {:?}\n{planes}", started.elapsed());
}
