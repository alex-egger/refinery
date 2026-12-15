//! The page the window shows: the side, the conversation, what waits for the user, the composer,
//! and the facts the terminal puts in its deck and on its status line.
//!
//! The page owns nothing the loop owns. It is told what the loop committed and what its last
//! frame said, and it answers through the loop's own input: its text goes in as a paste followed
//! by Enter, a waiting call is answered by the key the terminal takes, and a saved conversation
//! is taken up with `/resume`. Nothing goes in while the session is still starting or a call
//! waits for its answer, because the terminal would drop it. The newest block is at the foot of
//! the window and stays in view as blocks are added.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Instant;

use crossterm::event::Event;
use dioxus_native::prelude::*;
use dioxus_native::winit::event::WindowEvent;
use dioxus_native::{use_window, use_window_event};
use futures_channel::mpsc::UnboundedReceiver;
use futures_util::StreamExt;
use tokio::sync::mpsc;

use crate::blocks::{self, Look};
use crate::hands;
use crate::{DRIVEN, SMOKE};
use crate::{
	items::Item,
	link::{
		Acting, Answer, ApprovalCard, Boot, InputSender, Saved, ToWindow, answer, submit,
		take_acting, take_over,
	},
	markdown::Doc,
	status::Status,
	style,
};

/// One block of the conversation as the page keeps it: what was committed, with the key the
/// list is diffed by, and for the model's text what its Markdown was read into.
struct Entry {
	id: u64,
	item: Item,
	doc: Doc,
}

/// Below this many pixels of the window's own size the side is not shown: the conversation
/// needs the room.
const WIDE_ENOUGH: f64 = 880.0;

/// What the composer says before anything is written in it.
const PLACEHOLDER: &str = "Message refinery…";

/// A conversation that begins again, as the terminal takes it.
const FRESH: &str = "/clear";

/// The window's ends of its channels, kept for the page's life.
///
/// The page is asked for itself again on every change, and its callbacks are made again on each
/// draw, with whatever that draw was handed. What `main` leaves can be taken only once, so it is
/// taken on the first draw and kept, and a later draw is handed the same. When it was taken on
/// every draw instead, the second and every later one were handed a channel with nobody at the
/// other end: Enter, the Send button, an answer to a call and the way to a conversation all did
/// nothing, and nothing said so.
#[derive(Clone)]
struct Ends {
	/// The loop's input.
	input: InputSender,
	/// What the loop's thread tells the window, until the page's coroutine takes it.
	told: Rc<RefCell<Option<UnboundedReceiver<ToWindow>>>>,
	/// What a check does at the window, the same way.
	acted: Rc<RefCell<Option<Acting>>>,
}

impl Ends {
	/// Take what `main` left; or channels with nobody at the other end, so that a page shown
	/// with no loop behind it is shown all the same.
	fn take() -> Self {
		let (told, input) = match take_over() {
			Some(ends) => (Some(ends.told), ends.input),
			None => {
				let (told_by, told) = futures_channel::mpsc::unbounded::<ToWindow>();
				drop(told_by);
				let (input, read) = mpsc::unbounded_channel::<Event>();
				drop(read);
				(Some(told), input)
			}
		};
		Self {
			input,
			told: Rc::new(RefCell::new(told)),
			acted: Rc::new(RefCell::new(take_acting())),
		}
	}

	/// The receiver of what the loop's thread tells the window: for the page's coroutine to take
	/// on the first draw, and `None` after. The guard is dereferenced on purpose: it has a
	/// `take` of its own, which hands the guard back and leaves the receiver where it was.
	fn told(&self) -> Option<UnboundedReceiver<ToWindow>> {
		(*self.told.borrow_mut()).take()
	}

	/// What a check does at the window, the same way.
	fn acted(&self) -> Option<Acting> {
		(*self.acted.borrow_mut()).take()
	}
}

/// The window's ends, taken once and kept for the page's life.
fn kept_ends() -> Ends {
	use_hook(Ends::take)
}

/// Whether a key pressed in the composer is the Enter that sends: Enter on its own. Shift+Enter
/// is a line break.
fn is_send(key: &Key, shift: bool) -> bool {
	let enter = matches!(key, Key::Named(NamedKey::Enter))
		|| matches!(key, Key::Character(typed) if typed == "\r" || typed == "\n");
	enter && !shift
}

/// Why the composer takes nothing just now, as the dock says it.
fn held_for(splash: bool, waiting: bool, asked: bool) -> Option<&'static str> {
	if splash {
		Some("The session is starting. Nothing goes in until it is up.")
	} else if waiting {
		Some("A call waits for your answer above. Nothing else goes in until it has one.")
	} else if asked {
		Some("A prompt above waits. Nothing else goes in until it is gone.")
	} else {
		None
	}
}

/// Whether the window is wide enough for the side, from its size in pixels and its scale.
fn wide_enough(pixels: u32, scale: f64) -> bool {
	scale > 0.0 && f64::from(pixels) / scale >= WIDE_ENOUGH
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
	let mut boot = use_signal(|| Some(Boot::default()));
	let mut draft = use_signal(String::new);
	let mut now = use_signal(Instant::now);
	let mut recents = use_signal(Vec::<Saved>::new);
	// The tool results whose whole output is shown; the rest shows its first lines.
	let mut open = use_signal(HashSet::<u64>::new);
	// The block that came in last: it is the one that fades in, as `blocks::entry` says.
	let mut arrived = use_signal(|| None::<u64>);

	let ends = kept_ends();
	let input = ends.input.clone();

	let window = use_window();
	let mut wide = use_signal(|| {
		let size = window.surface_size();
		wide_enough(size.width, window.scale_factor())
	});

	// The page's own node in the renderer, for a check that acts at the window (`hands`), and
	// what it is told to do there: the events are queued on the document, and a frame is asked
	// for, since that is when they go in.
	let document = use_hook(hands::Kept::default);
	let mut acted = ends.acted();
	let told_window = window.clone();
	let told_node = document.clone();
	use_coroutine(move |_: UnboundedReceiver<()>| {
		let taken = acted.take();
		let window = told_window.clone();
		let document = told_node.clone();
		async move {
			let Some(Acting {
				told: mut acted,
				done,
			}) = taken
			else {
				return;
			};
			while let Some(what) = acted.next().await {
				let did = hands::act(&document, what.clone());
				println!("refinery-gui: at the window {what:?}: {did}");
				// Said before the events go in: whether the page had what it takes, not what
				// they did.
				let _ = done.send(did);
				window.request_redraw();
			}
		}
	});

	// A driven run asks for the window to be closed with a message. The event loop can be ended
	// only from inside one of its own events, so the ask is noted and a redraw is asked for; the
	// next event ends the loop, the window goes with it, and `main` ends the session. The
	// window's size is read here too, since it is only here that it is told.
	let mut closing = use_signal(|| false);
	let watched = window.clone();
	use_window_event(move |event: &WindowEvent, event_loop| {
		if let WindowEvent::SurfaceResized(size) = event {
			wide.set(wide_enough(size.width, watched.scale_factor()));
		}
		if *closing.read() {
			event_loop.exit();
		}
	});

	// What the loop's thread tells the window, taken as it comes. The hook's closure may be
	// asked for its future again, so the receiver is kept with the ends, where it can be taken
	// only once.
	let mut told = ends.told();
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
						// The model's text is read once, here, and not on every frame after.
						let doc = match &item {
							Item::Assistant { markdown } => crate::markdown::read(markdown),
							_ => Doc::default(),
						};
						let id = next_id();
						next_id.set(id + 1);
						transcript.write().push(Entry { id, item, doc });
						arrived.set(Some(id));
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
					// A nudge to look at the clocks. Nothing is running while idle, so nothing moves.
					ToWindow::Tick => {
						if status.read().busy() {
							now.set(Instant::now());
						}
					}
					ToWindow::Close => {
						closing.set(true);
						window.request_redraw();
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
	let answer_with = use_callback({
		let input = input.clone();
		move |choice: Answer| {
			answer(&input, choice);
		}
	});
	let begin = use_callback({
		let input = input.clone();
		move |_: ()| {
			submit(&input, FRESH);
		}
	});
	let take_up = use_callback({
		let input = input.clone();
		move |id: i64| {
			submit(&input, &format!("/resume {id}"));
		}
	});
	let show_all = use_callback(move |id: u64| {
		let mut shown = open.write();
		if !shown.insert(id) {
			shown.remove(&id);
		}
	});

	let facts = status.read().clone();
	let waiting = approval.read().clone();
	let asked = *secret_asked.read();
	let secret_said = *secret_note.read();
	let setup = first_run.read().clone();
	let splash = boot.read().clone();
	let held = held_for(splash.is_some(), waiting.is_some(), asked);
	let has_draft = !draft.read().trim().is_empty();
	let activity = match facts.turn.as_ref() {
		Some(turn) => turn.activity(*now.read()),
		None => "idle".to_string(),
	};
	let speaker = if facts.model.is_empty() {
		"refinery"
	} else {
		facts.model.as_str()
	};
	let shown = open.read();
	let look = Look {
		model: speaker,
		open: &shown,
		show_all,
		arrived: arrived(),
	};

	rsx! {
		div {
			style: "{style::ROOT}",
			onmounted: move |event| {
				hands::keep(&document, &event);
				// A check reads this, and only the page can say it: the window is really up.
				if SMOKE.load(Ordering::Relaxed) || DRIVEN.load(Ordering::Relaxed) {
					println!("refinery-gui: page mounted");
				}
			},

			style { "{style::SHEET}" }

			if let Some(lines) = setup {
				{first_run_view(&lines)}
			} else {
				if *wide.read() {
					{side(recents, &facts, begin, take_up)}
				}
				div { style: "{style::MAIN}",
					{bar(&facts, *wide.read(), begin)}
					div { style: "{style::TRANSCRIPT}",
						if let Some(splash) = splash.as_ref() {
							{splash_view(splash)}
						}
						if let Some(turn) = facts.turn.as_ref() {
							{blocks::live(&turn.live, speaker)}
						}
						for entry in transcript.read().iter().rev() {
							{blocks::entry(entry.id, &entry.item, Some(&entry.doc), &look)}
						}
					}
					if let Some(card) = waiting.as_ref() {
						div { style: "{style::IN_DOCK}", {blocks::ask(card, answer_with)} }
					}
					if secret_said {
						{secret_view()}
					}
					{composer(draft, has_draft, held, *wide.read(), send)}
					{status_line(&facts, &activity)}
				}
			}
		}
	}
}

/// The side: the way to a new conversation, the ones saved for this workspace, and what this
/// session is.
fn side(
	recents: Signal<Vec<Saved>>,
	facts: &Status,
	begin: Callback<()>,
	take_up: Callback<i64, ()>,
) -> Element {
	let saved: Vec<Saved> = recents.read().clone();
	rsx! {
		div { style: "{style::SIDE}",
			div { style: "{style::BRAND}",
				div { style: "{style::MARK}", {blocks::mark()} }
				div { style: "{style::BRAND_NAME}", "refinery" }
			}
			div { style: "{style::SIDE_PART}", {blocks::fresh(begin, true)} }
			div { style: "{style::SIDE_PART}", div { style: "{style::SIDE_LABEL}", "Recent" } }
			div { style: "{style::SAVED_LIST}",
				if saved.is_empty() {
					div { style: "{style::SIDE_EMPTY}", "Nothing is saved for this workspace yet." }
				}
				for one in &saved {
					{blocks::saved(one, take_up)}
				}
			}
			{foot(facts)}
		}
	}
}

/// The foot of the side: what this session answers through, and what it has used.
fn foot(facts: &Status) -> Element {
	let context = facts.context_share();
	let (track, fill) = style::bar(context.unwrap_or(0.0));
	let context_said = match context {
		Some(share) => format!("{:.0}%", share * 100.0),
		None => "no limit".to_string(),
	};
	let model = if facts.model.is_empty() {
		"no model chosen"
	} else {
		facts.model.as_str()
	};
	rsx! {
		div { style: "{style::SIDE_FOOT}",
			div { style: "{style::FOOT_MODEL}", "{model}" }
			div { style: "{style::FOOT_PROVIDER}", "{facts.verbosity.label()} · {facts.tool_count} tools" }
			{fact("context", context_said)}
			span { style: "{track}", div { style: "{fill}" } }
			{fact("tokens", refinery_tui::theme::format_tokens(facts.session_tokens))}
			{fact("spent", format!("${:.4}", facts.session_cost))}
		}
	}
}

/// One line of the side's foot.
fn fact(name: &str, says: String) -> Element {
	rsx! {
		div { style: "{style::FACT}",
			span { "{name}" }
			span { style: "{style::FACT_SAYS}", "{says}" }
		}
	}
}

/// The bar over the conversation.
fn bar(facts: &Status, wide: bool, begin: Callback<()>) -> Element {
	let model = facts.model.clone();
	rsx! {
		div { style: "{style::BAR}",
			if !wide {
				{blocks::fresh(begin, false)}
			}
			div { style: "{style::BAR_NAME}", "{facts.workspace}" }
			if !wide && !model.is_empty() {
				span { style: "{style::CHIP}", "{model}" }
			}
			span { style: "{style::CHIP}", "{facts.verbosity.label()}" }
			span { style: "{style::CHIP}", "{facts.message_count} messages" }
			div { style: "{style::SPRING}" }
		}
	}
}

/// The dock: what the composer says when it is held, or the composer itself.
fn composer(
	mut draft: Signal<String>,
	has_draft: bool,
	held: Option<&'static str>,
	wide: bool,
	send: Callback<()>,
) -> Element {
	if let Some(why) = held {
		return rsx! {
			div { style: "{style::DOCK}", div { style: "{style::NOTICE}", "{why}" } }
		};
	}
	let send_look = if has_draft {
		&style::SEND
	} else {
		&style::SEND_DIM
	};
	let send_class = if has_draft { "send" } else { "send idle" };
	let arrow = if has_draft { style::BG } else { style::TEXT_3 };
	// In a narrow window the whole hint would wrap onto a second line, so only the two ways of
	// the keyboard are named there, and the slash command is left out.
	let hint = if wide {
		"Enter sends · Shift+Enter breaks the line · a slash begins a command"
	} else {
		"Enter sends · Shift+Enter breaks the line"
	};
	rsx! {
		div { style: "{style::DOCK}",
			div { class: "composer", style: "{style::COMPOSER}",
				div { style: "{style::FIELD}",
					textarea {
						style: "{style::COMPOSER_TEXT}",
						rows: "3",
						value: "{draft}",
						oninput: move |event| draft.set(event.value()),
						onkeydown: move |event| {
							if is_send(&event.key(), event.modifiers().contains(Modifiers::SHIFT)) {
								event.prevent_default();
								send.call(());
							}
						},
					}
					if !has_draft {
						div { style: "{style::PLACE}", "{PLACEHOLDER}" }
					}
				}
				div { style: "{style::COMPOSER_FOOT}",
						span { style: "{style::HINT}", "{hint}" }
					button {
						class: "{send_class}",
						style: "{send_look}",
						onclick: move |_| send.call(()),
						div { style: "{style::TOOL_HEAD}", {blocks::send(arrow)}, "Send" }
					}
				}
			}
		}
	}
}

/// The line under everything: what the agent is doing, and the session's facts.
fn status_line(facts: &Status, activity: &str) -> Element {
	let busy = facts.busy();
	let dot_look = if busy { style::DOT } else { style::DOT_IDLE };
	let dot_class = if busy { "busy" } else { "" };
	let tokens = format!(
		"{} tok",
		refinery_tui::theme::format_tokens(facts.session_tokens)
	);
	let (track, fill) = style::gauge(facts.context_share().unwrap_or(0.0));
	rsx! {
		div { style: "{style::STATUS}",
			span { style: "{style::ACTIVITY_ROW}",
				span { class: "{dot_class}", style: "{dot_look}" }
				span { style: "{style::ACTIVITY}", "{activity}" }
			}
			div { style: "{style::SPRING}" }
			span { style: "{style::STATUS_ITEM}", "{tokens}" }
			span { style: "{style::STATUS_ITEM}", "{facts.spend_label()}" }
			if facts.context_limit.is_some() {
				span { style: "{style::STATUS_ITEM}{track}", div { style: "{fill}" } }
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

/// The boot splash, alone at the foot of the conversation.
fn splash_view(splash: &Boot) -> Element {
	rsx! {
		div { style: "{style::ALONE}",
			div { style: "{style::BRAND}",
				div { style: "{style::MARK}", {blocks::mark()} }
				div { style: "{style::BRAND_NAME}", "refinery" }
			}
			for line in &splash.lines {
				div { style: "{style::ALONE_LINE}", "{line}" }
			}
			div { style: "{style::ALONE_NOTE}", "The session is starting." }
		}
	}
}

/// The screen for a machine with no model to answer with. The loop has already ended here, and
/// said the same in the terminal the window was started from.
fn first_run_view(lines: &[String]) -> Element {
	rsx! {
		div { style: "{style::MAIN}",
			div { style: "{style::CENTER}",
				div { style: "{style::ALONE}",
					div { style: "{style::BRAND}",
						div { style: "{style::MARK}", {blocks::mark()} }
						div { style: "{style::BRAND_NAME}", "refinery" }
					}
					div { style: "{style::ALONE_TITLE}", "No model can answer on this machine yet" }
					for line in lines {
						div { style: "{style::ALONE_LINE}", "{line}" }
					}
					p { style: "{style::ALONE_TEXT}",
						"This window cannot choose what the machine fetches, and nothing on it can answer yet. Run "
						span { style: "{style::TO_TYPE}", "refinery setup" }
						" in a terminal and open the window again; "
						span { style: "{style::TO_TYPE}", "refinery doctor" }
						" says what is missing."
					}
				}
			}
		}
	}
}

/// Why the prompt for a secret went away unanswered.
fn secret_view() -> Element {
	rsx! {
		div { style: "{style::IN_DOCK}",
			div { style: "{style::NOTICE}",
				"This window takes no secret yet: what is typed into its fields can be read on the screen. The prompt was left unanswered. Run "
				span { style: "{style::TO_TYPE}", "refinery setup" }
				" in a terminal."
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
		let why = held_for(true, false, false).unwrap_or_default();
		assert!(why.starts_with("The session is starting"), "{why}");
		let why = held_for(false, true, false).unwrap_or_default();
		assert!(why.starts_with("A call waits"), "{why}");
		let why = held_for(false, false, true).unwrap_or_default();
		assert!(why.starts_with("A prompt"), "{why}");
		assert_eq!(held_for(false, false, false), None);
	}

	/// A page is drawn again on every change, and its callbacks are made again on each draw. The
	/// loop's channel is taken on the first draw and kept: the second draw is handed the same
	/// one, with the loop still at the other end. Taken on every draw, the second found nothing
	/// to take and was handed a channel with nobody at the other end.
	#[test]
	fn the_loop_s_channel_is_kept_across_the_page_s_draws() {
		use crate::link::{WindowEnds, hand_over};
		use dioxus_native::prelude::dioxus_vdom::Mutations;

		thread_local! {
			static HANDED: RefCell<Vec<InputSender>> = const { RefCell::new(Vec::new()) };
		}
		fn page() -> Element {
			HANDED.with(|handed| handed.borrow_mut().push(kept_ends().input.clone()));
			rsx! {
				div { "the page" }
			}
		}
		let (_told_by, told) = futures_channel::mpsc::unbounded::<ToWindow>();
		let (input, mut read) = mpsc::unbounded_channel::<Event>();
		hand_over(WindowEnds { told, input });
		let mut vdom = VirtualDom::new(page);
		let mut drawn = Mutations::default();
		vdom.rebuild(&mut drawn);
		vdom.mark_all_dirty();
		vdom.render_immediate(&mut drawn);
		let handed = HANDED.with(|handed| std::mem::take(&mut *handed.borrow_mut()));
		assert_eq!(handed.len(), 2, "the page was drawn twice");
		for (draw, input) in handed.iter().enumerate() {
			assert!(
				submit(input, "hello"),
				"draw {}: the loop is at the other end",
				draw + 1
			);
		}
		let mut got = 0;
		while read.try_recv().is_ok() {
			got += 1;
		}
		assert_eq!(got, 4, "two prompts, a paste and an Enter each");
	}

	/// The side is shown by the window's own size, not by its pixels: a window that is twice as
	/// fine is the same window.
	#[test]
	fn the_side_is_shown_by_the_window_s_own_size() {
		assert!(wide_enough(1100, 1.0));
		assert!(wide_enough(2200, 2.0));
		assert!(!wide_enough(500, 1.0));
		assert!(!wide_enough(1000, 2.0));
		assert!(!wide_enough(1100, 0.0), "no scale is no size");
	}
}
