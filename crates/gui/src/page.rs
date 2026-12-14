//! The page the window shows: the static console the skeleton is.
//!
//! A header, a scrolling list of rows, and a composer — an input and a button that appends
//! the typed text as a row. The colours are the terminal's palette in its direction without
//! importing it: steel darks and the one flame accent (`crates/tui/src/theme.rs`).
//!
//! Started with `--smoke` (`crate::SMOKE`), the page prints one line from its mount handler
//! — which only runs once the window is really up — and exits with status 0 a second later,
//! so a check can run it with nobody there to close the window.

use std::sync::atomic::Ordering;
use std::time::Duration;

use dioxus_native::prelude::*;

use crate::SMOKE;
use crate::rows::{ROW_COUNT, initial_rows};

pub fn app() -> Element {
	let mut rows = use_signal(initial_rows);
	let mut draft = use_signal(String::new);

	rsx! {
		div {
			style: "display:flex;flex-direction:column;height:100vh;background:#10141a;color:#d9dfe7;",
			onmounted: move |_| {
				println!("refinery-gui: page mounted, {ROW_COUNT} rows loaded");
				if SMOKE.load(Ordering::Relaxed) {
					// One breath of window, then the smoke run ends on its own.
					std::thread::spawn(|| {
						std::thread::sleep(Duration::from_secs(1));
						std::process::exit(0);
					});
				}
			},

			div {
				style: "padding:12px 16px;background:#1b2129;font-size:18px;font-weight:bold;color:#f4f6f9;border-bottom:1px solid #3e4c5e;",
				"refinery — chat console"
			}

			div {
				style: "flex:1;overflow-y:auto;padding:8px 16px;",
				for (i, row) in rows.read().iter().enumerate() {
					div {
						key: "{i}",
						style: "padding:6px 10px;margin:4px 0;background:#1b2129;border-radius:6px;",
						"{row}"
					}
				}
			}

			div {
				style: "display:flex;gap:8px;padding:10px 16px;border-top:1px solid #3e4c5e;background:#1b2129;",
				input {
					style: "flex:1;padding:8px 10px;border-radius:6px;border:1px solid #3e4c5e;background:#10141a;color:#d9dfe7;",
					value: "{draft}",
					oninput: move |event| draft.set(event.value()),
				}
				button {
					style: "padding:8px 14px;border-radius:6px;border:none;background:#ff9e42;color:#10141a;font-weight:bold;",
					onclick: move |_| {
						let text = draft.read().clone();
						if !text.is_empty() {
							rows.write().push(text);
							draft.set(String::new());
						}
					},
					"Append"
				}
			}
		}
	}
}
