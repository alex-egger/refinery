//! The page the window shows: the conversation, what waits for the user, the composer, and the
//! facts the terminal puts in its deck and on its status line.
//!
//! The page owns nothing the loop owns. It is told what the loop committed and what its last
//! frame said, and it answers through the loop's own input: its text goes in as a paste followed
//! by Enter, and a waiting call is answered by the key the terminal takes. Nothing goes in while
//! the session is still starting or a call waits for its answer, because the terminal would drop
//! it. The newest block is at the foot of the window and stays in view as blocks are added.

use std::sync::atomic::Ordering;
use std::time::Instant;

use crossterm::event::Event;
use dioxus_native::prelude::*;
use dioxus_native::winit::event::WindowEvent;
use dioxus_native::{use_window, use_window_event};
use futures_channel::mpsc::UnboundedReceiver;
use futures_util::StreamExt;
use tokio::sync::mpsc;

use crate::{DRIVEN, SMOKE};
use crate::{
	items::Item,
	link::{Answer, ApprovalCard, Boot, InputSender, ToWindow, answer, submit, take_over},
	status::{Live, Status},
	style,
};

/// One block of the conversation as the page keeps it, with the key the list is diffed by.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
	id: u64,
	item: Item,
}

/// The window's ends of both channels, left by `main`; or channels with nobody at the other
/// end, so that a page shown with no loop behind it is shown all the same.
fn ends() -> (UnboundedReceiver<ToWindow>, InputSender) {
	match take_over() {
		Some(ends) => (ends.told, ends.input),
		None => {
			let (told_by, told) = futures_channel::mpsc::unbounded::<ToWindow>();
			drop(told_by);
			let (input, read) = mpsc::unbounded_channel::<Event>();
			drop(read);
			(told, input)
		}
	}
}

/// Whether a key pressed in the composer is the Enter that sends: Enter on its own. Shift+Enter
/// is a line break.
fn is_send(key: &Key, shift: bool) -> bool {
	let enter = matches!(key, Key::Named(NamedKey::Enter))
		|| matches!(key, Key::Character(typed) if typed == "\r" || typed == "\n");
	enter && !shift
}

/// Why the composer takes nothing just now, as the line under the window says it.
fn held_for(splash: bool, waiting: bool, asked: bool) -> Option<&'static str> {
	if splash {
		Some("the session is starting")
	} else if waiting {
		Some("a call waits for an answer above; nothing else goes in until it has one")
	} else if asked {
		Some("a prompt above waits; nothing else goes in until it is gone")
	} else {
		None
	}
}

pub fn app() -> Element {
	let mut transcript = use_signal(Vec::<Entry>::new);
	let mut next_id = use_signal(|| 0u64);
	let mut status = use_signal(Status::default);
	let mut approval = use_signal(|| None::<ApprovalCard>);
	let mut secret_asked = use_signal(|| false);
	// Why the prompt for a secret went away unanswered, kept up until something new is committed:
	// the prompt itself is over before the window has drawn it once.
	let mut secret_note = use_signal(|| false);
	let mut first_run = use_signal(|| None::<Vec<String>>);
	let mut recents = use_signal(Vec::<crate::link::Saved>::new);

	let mut boot = use_signal(|| Some(Boot::default()));
	let mut draft = use_signal(String::new);
	let mut now = use_signal(Instant::now);

	let (told, input) = ends();

	// A driven run asks for the window to be closed with a message. The event loop can be ended
	// only from inside one of its own events, so the ask is noted and a redraw is asked for; the
	// next event ends the loop, the window goes with it, and `main` ends the session.
	let mut closing = use_signal(|| false);
	let window = use_window();
	use_window_event(move |_: &WindowEvent, event_loop| {
		if *closing.read() {
			event_loop.exit();
		}
	});

	// What the loop's thread tells the window, taken as it comes. The hook's closure may be
	// asked for its future again, so the receiver is kept where it can be taken only once.
	let mut told = Some(told);
	use_coroutine(move |_: UnboundedReceiver<()>| {
		let taken = told.take();
		let window = window.clone();
		async move {
			let Some(mut told) = taken else {
				return;
			};
			while let Some(message) = told.next().await {
				match message {
					ToWindow::Item { item, .. } => {
						if SMOKE.load(Ordering::Relaxed) {
							println!("refinery-gui: page took item {}", item.kind());
						}
						let id = next_id();
						next_id.set(id + 1);
						transcript.write().push(Entry { id, item });
						boot.set(None);
						secret_note.set(false);
					}
					ToWindow::Status(facts) => status.set(*facts),
					ToWindow::Boot(splash) => boot.set(Some(splash)),
					ToWindow::Approval(card) => approval.set(card),
					ToWindow::Secret(asked) => {
						secret_asked.set(asked.is_some());
						if asked.is_some() {
							secret_note.set(true);
						}
					}
					ToWindow::FirstRun(lines) => first_run.set(Some(lines)),
					ToWindow::Recents(saved) => recents.set(saved),
					ToWindow::Close => {
						closing.set(true);
						window.request_redraw();
					}
					// A nudge to look at the clocks. Nothing is running while idle, so nothing moves.
					ToWindow::Tick => {
						if status.read().busy() {
							now.set(Instant::now());
						}
					}
				}
			}
		}
	});

	// The composer's text, sent as the terminal takes a paste and Enter. Nothing is sent while
	// the composer is held: the text stays where it is, for when it is let go.
	let send = use_callback({
		let input = input.clone();
		move |_: ()| {
			let held = held_for(
				boot.read().is_some(),
				approval.read().is_some(),
				*secret_asked.read(),
			);
			if held.is_some() {
				return;
			}
			let text = draft.read().trim().to_string();
			if !text.is_empty() && submit(&input, &text) {
				draft.set(String::new());
			}
		}
	});
	let answer_with = use_callback(move |choice: Answer| {
		answer(&input, choice);
	});

	let facts = status.read().clone();
	let waiting = approval.read().clone();
	let asked = *secret_asked.read();
	let secret_said = *secret_note.read();
	let setup = first_run.read().clone();
	let splash = boot.read().clone();
	let held = held_for(splash.is_some(), waiting.is_some(), asked);
	let activity = match facts.turn.as_ref() {
		Some(turn) => turn.activity(*now.read()),
		None => "idle".to_string(),
	};

	rsx! {
		div {
			style: "{style::ROOT}",
			onmounted: move |_| {
				// A check reads this, and only the page can say it: the window is really up.
				if SMOKE.load(Ordering::Relaxed) || DRIVEN.load(Ordering::Relaxed) {
					println!("refinery-gui: page mounted");
				}
			},

			if let Some(lines) = setup {
				{setup_view(&lines)}
			} else {
				div { style: "{style::header()}",
					span { style: "{style::label(style::FLAME)}", "refinery" }
					if !facts.model.is_empty() {
						span { style: "{style::MUTED_TEXT} nowrap",
							"{facts.workspace} · {facts.model} · {facts.verbosity.label()}"
						}
					}
				}
				div { style: "{style::TRANSCRIPT}",
					if let Some(splash) = splash.as_ref() {
						{splash_view(splash)}
					}
					if let Some(turn) = facts.turn.as_ref() {
						{live_block(&turn.live)}
					}
					for entry in transcript.read().iter().rev() {
						{
							rsx! {
								div { key: "{entry.id}",
									{body(&entry.item)}
								}
							}
						}
					}
				}
				if let Some(card) = waiting.as_ref() {
					{ask_view(card, answer_with)}
				}
				if secret_said {
					{secret_view()}
				}
				div { style: "{style::COMPOSER_BOX}",
					if let Some(why) = held {
						p { style: "{style::HOLD}", "{why}" }
					} else {
						textarea {
							style: "{style::COMPOSER_INPUT}",
							rows: "3",
							value: "{draft}",
							oninput: move |event| draft.set(event.value()),
							onkeydown: move |event| {
								if is_send(&event.key(), event.modifiers().contains(Modifiers::SHIFT)) {
									event.prevent_default();
									send(());
								}
							},
						}
						button { style: "{style::button(true)}", onclick: move |_| send(()), "Send" }
					}
				}
				div { style: "{style::STATUS}",
					span { style: "{style::STATUS_ITEM}", "{activity}" }
					span { style: "{style::STATUS_ITEM}", "{facts.tokens_label()}" }
					span { style: "{style::STATUS_ITEM}", "{facts.spend_label()}" }
					if let Some(share) = facts.context_share() {
						{
							let (track, fill) = style::gauge(share);
							rsx! {
								span { style: "{style::STATUS_ITEM}{track}", div { style: "{fill}" } }
							}
						}
					}
					if let Some(out) = facts.subagents_label() {
						span { style: "{style::STATUS_ITEM}", "{out}" }
					}
					if facts.queued_prompts > 0 {
						span { style: "{style::STATUS_ITEM}", "{facts.queued_prompts} queued" }
					}
				}
			}
		}
	}
}

/// The screen for a machine with no model to answer with. The loop has already ended here, and
/// said the same in the terminal the window was started from.
fn setup_view(lines: &[String]) -> Element {
	rsx! {
		div { style: "{style::ask(style::WARN)}",
			for line in lines {
				p { style: "{style::MONO}", "{line}" }
			}
			p { style: "{style::TEXT}",
				"This window cannot choose what the machine fetches, and nothing on it can answer \
				yet. Run `refinery setup` in a terminal and open the window again; `refinery doctor` \
				says what is missing."
			}
		}
	}
}

/// The boot splash, as the terminal draws it.
fn splash_view(splash: &Boot) -> Element {
	rsx! {
		div { style: "{style::block(style::DIM)}",
			for line in &splash.lines {
				p { style: "{style::MONO}", "{line}" }
			}
		}
	}
}

/// What is on the screen before it is committed: the model's text as it streams, what it is
/// thinking, the arguments of a call, or a countdown.
fn live_block(live: &Live) -> Element {
	match live {
		Live::None => rsx! {},
		Live::Reasoning { text } => rsx! {
			div { style: "{style::block(style::VIOLET)}",
				p { style: "{style::label(style::VIOLET)}", "thinking" }
				p { style: "{style::MUTED_TEXT}", "{text}" }
			}
		},
		Live::Text { markdown } => rsx! {
			div { style: "{style::block(style::BRIGHT)}",
				p { style: "{style::TEXT}", "{markdown}" }
			}
		},
		Live::ToolArgs { name, json } => rsx! {
			div { style: "{style::block(style::FLAME)}",
				p { style: "{style::label(style::FLAME)}", "● {name}" }
				p { style: "{style::MONO}", "{json}" }
			}
		},
		Live::Backoff {
			label,
			attempt,
			max_attempts,
			remaining,
			..
		} => {
			let left = refinery_tui::format_duration(*remaining);
			rsx! {
				div { style: "{style::block(style::WARN)}",
					p { style: "{style::TEXT}",
						"{label} · attempt {attempt}/{max_attempts} · {left} left"
					}
				}
			}
		}
	}
}

/// One committed block, tinted as the terminal tints it: the user's words in the accent, the
/// model's bright, a note dim, an error red.
fn body(item: &Item) -> Element {
	match item {
		Item::Banner(banner) => {
			let version = &banner.version;
			let workspace = &banner.workspace;
			let model = &banner.model;
			let provider = &banner.provider;
			let endpoint = &banner.endpoint;
			let tools = banner.total_tool_count;
			rsx! {
				div { style: "{style::block(style::FLAME)}",
					p { style: "{style::TEXT}", "refinery {version} · {workspace}" }
					p { style: "{style::MUTED_TEXT}",
						"{model} through {provider} · {endpoint} · {tools} tools"
					}
					for warning in &banner.warnings {
						p { style: "color:{style::WARN};margin:2px 0;", "{warning}" }
					}
				}
			}
		}
		Item::User { text } => rsx! {
			div { style: "{style::block(style::FLAME)}",
				p { style: "{style::TEXT}", "❯ {text}" }
			}
		},
		Item::Assistant { markdown } => rsx! {
			div { style: "{style::block(style::BRIGHT)}",
				p { style: "{style::TEXT}", "{markdown}" }
			}
		},
		Item::Reasoning { text } => rsx! {
			div { style: "{style::block(style::VIOLET)}",
				p { style: "{style::label(style::VIOLET)}", "thinking" }
				p { style: "{style::MUTED_TEXT}", "{text}" }
			}
		},
		Item::ToolCall { name, arguments } => rsx! {
			div { style: "{style::block(style::FLAME)}",
				p { style: "{style::MONO}", "● {name}  {arguments}" }
			}
		},
		Item::ToolResult {
			name,
			is_error,
			elapsed,
			body,
		} => {
			let tint = if *is_error { style::ERR } else { style::DIM };
			let took = elapsed
				.map(refinery_tui::format_duration)
				.unwrap_or_default();
			rsx! {
				div { style: "{style::block(tint)}",
					p { style: "{style::label(tint)}", "↳ {name} {took}" }
					for line in body {
						p { style: "{style::MONO}", "{line}" }
					}
				}
			}
		}
		Item::Note { title, body } => rsx! {
			div { style: "{style::block(style::DIM)}",
				p { style: "{style::label(style::MUTED)}", "· {title}" }
				for line in body {
					p { style: "{style::MONO}", "{line}" }
				}
			}
		},
		Item::NoteLine { title, rest } => rsx! {
			div { style: "{style::block(style::DIM)}",
				p { style: "{style::MONO}", "· {title} {rest}" }
			}
		},
		Item::Error { message } => rsx! {
			div { style: "{style::block(style::ERR)}",
				p { style: "{style::TEXT}", "× {message}" }
			}
		},
		Item::Footer(facts) => {
			let said = facts.said();
			rsx! {
				div { style: "{style::block(style::DIM)}",
					p { style: "{style::MUTED_TEXT}", "{said}" }
				}
			}
		}
	}
}

/// A call that waits for the user, over the composer: what it wants, and the answers the
/// terminal's keys give.
fn ask_view(card: &ApprovalCard, answer_with: Callback<Answer, ()>) -> Element {
	rsx! {
		div { style: "{style::ask(style::WARN)}",
			p { style: "{style::label(style::WARN)}", "{card.tool}" }
			for line in &card.about {
				p { style: "{style::MONO}", "{line}" }
			}
			div { style: "{style::ASK_ROW}",
				button {
					style: "{style::button(true)}",
					onclick: move |_| answer_with(Answer::Once),
					"Once"
				}
				if card.remembers {
					button {
						style: "{style::button(false)}",
						onclick: move |_| answer_with(Answer::Always),
						"Always for this tool"
					}
				}
				button {
					style: "{style::button(false)}",
					onclick: move |_| answer_with(Answer::Refuse),
					"Refuse"
				}
			}
		}
	}
}

/// Why the prompt for a secret went away unanswered.
fn secret_view() -> Element {
	rsx! {
		div { style: "{style::ask(style::WARN)}",
			p { style: "{style::TEXT}",
				"This window takes no secret yet: what is typed into its fields can be read on the \
				screen. The prompt was left unanswered. Run `refinery setup` in a terminal."
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn pressed(key: Key, shift: bool) -> bool {
		is_send(&key, shift)
	}

	#[test]
	fn enter_sends_and_shift_enter_does_not() {
		assert!(pressed(Key::Named(NamedKey::Enter), false));
		assert!(pressed(Key::Character("\r".into()), false));
		assert!(!pressed(Key::Named(NamedKey::Enter), true));
	}

	#[test]
	fn no_other_key_sends() {
		assert!(!pressed(Key::Character("a".into()), false));
		assert!(!pressed(Key::Character("\n".into()), true));
	}

	/// The composer takes nothing until the session is up, and nothing beside a call's answer
	/// while one waits.
	#[test]
	fn the_composer_is_held_while_the_session_starts_and_while_a_call_waits() {
		assert_eq!(
			held_for(true, false, false),
			Some("the session is starting")
		);
		assert_eq!(held_for(true, true, false), Some("the session is starting"));
		assert!(held_for(false, true, false).is_some_and(|why| why.contains("call waits")));
		assert!(held_for(false, false, true).is_some_and(|why| why.contains("prompt")));
		assert_eq!(held_for(false, false, false), None);
	}
}
