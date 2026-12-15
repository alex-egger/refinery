//! What a hand does at the window, for a check with nobody there.
//!
//! The other steps of a driven run enter through the loop's own channel, behind the window, so
//! they exercise the loop and the front-end and not the renderer. These go in at the window:
//! the page is handed the events a keypress and a click bring, as the renderer's own shell
//! queues them on the document, and they go through the page's handlers to the loop: the
//! composer's field, Enter, the Send button.

use std::cell::RefCell;
use std::rc::Rc;

use blitz_traits::events::{
	BlitzKeyEvent, DomEvent, DomEventData, EventDispatchSource, KeyState,
};
use dioxus_native::prelude::*;
use dioxus_native::{NodeHandle, NodeId};

use crate::link::Hands;

/// The page's own node in the renderer, as its mount event hands it over.
pub type Kept = Rc<RefCell<Option<NodeHandle>>>;

/// Keep the page's node, the first time it is mounted.
pub fn keep(kept: &Kept, event: &MountedEvent) {
	if kept.borrow().is_some() {
		return;
	}
	let Some(node) = event.data.downcast::<NodeHandle>() else {
		return;
	};
	*kept.borrow_mut() = Some(node.clone());
}

/// The event a key pressed in the page brings, as the shell makes it from the window's.
fn pressed(target: NodeId, key: Key, code: Code, text: Option<String>) -> DomEvent {
	DomEvent::new(
		target,
		DomEventData::KeyDown(BlitzKeyEvent {
			key,
			code,
			modifiers: Modifiers::default(),
			location: Location::Standard,
			is_auto_repeating: false,
			is_composing: false,
			state: KeyState::Pressed,
			text: text.map(|typed| typed.into()),
		}),
		EventDispatchSource::Input,
	)
}

/// Do at the page what a hand does: the events are queued on the document and go in at its next
/// frame, through the page's own handlers. `false` when the page is not mounted yet, or the
/// selector finds nothing.
pub fn act(kept: &Kept, what: Hands) -> bool {
	let Some(page) = kept.borrow().clone() else {
		return false;
	};
	let mut doc = page.doc_mut();
	match what {
		Hands::Type(text) => {
			let Some(field) = doc.query_selector("textarea").ok().flatten() else {
				return false;
			};
			// A hand has clicked the field first.
			doc.set_focus_to(field);
			for typed in text.chars() {
				let typed = typed.to_string();
				doc.queue_event(pressed(
					field,
					Key::Character(typed.clone()),
					Code::Unidentified,
					Some(typed),
				));
			}
		}
		Hands::Enter => {
			let Some(field) = doc.query_selector("textarea").ok().flatten() else {
				return false;
			};
			doc.queue_event(pressed(
				field,
				Key::Named(NamedKey::Enter),
				Code::Enter,
				None,
			));
		}
		Hands::Click(selector) => {
			let Some(found) = doc.query_selector(&selector).ok().flatten() else {
				return false;
			};
			let Some(click) = doc
				.get_node(found)
				.map(|node| node.synthetic_click_event_data(Modifiers::default()))
			else {
				return false;
			};
			doc.queue_event(DomEvent::new(
				found,
				DomEventData::Click(click),
				EventDispatchSource::Input,
			));
		}
	}
	true
}
