use super::*;
use crate::tui::composer::ComposerAction;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn image(width: u32) -> ClipboardImage {
	let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
	bytes.extend_from_slice(&13u32.to_be_bytes());
	bytes.extend_from_slice(b"IHDR");
	bytes.extend_from_slice(&width.to_be_bytes());
	bytes.extend_from_slice(&9u32.to_be_bytes());
	ClipboardImage::from_bytes(bytes).unwrap()
}

fn text(line: &Option<Line<'static>>) -> String {
	line.as_ref()
		.map(|line| line.to_string())
		.unwrap_or_default()
}

#[test]
fn images_wait_with_the_draft_until_a_prompt_takes_them() {
	let mut c = Composer::default();
	assert!(c.attachment_line().is_none());
	c.attach(image(1100));
	c.attach(image(640));
	assert_eq!(c.attachment_count(), 2);
	assert_eq!(
		text(&c.attachment_line()),
		"▍ ▣ 2 images · 1100×9 png, 640×9 png · go with the next prompt · /paste drop"
	);

	let taken = c.take_attachments();
	assert_eq!(taken.len(), 2);
	assert!(c.attachment_line().is_none());

	for width in 0..8 {
		c.attach(image(width));
	}
	assert_eq!(c.attachment_count(), 6, "the earliest make way");
	assert_eq!(c.drop_attachments(), 6);
	assert_eq!(c.attachment_count(), 0);
}

#[test]
fn an_image_alone_can_be_sent_and_dropping_it_leaves_the_draft() {
	let mut c = Composer::default();
	assert_eq!(
		c.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
		ComposerAction::None,
		"nothing typed and nothing attached sends nothing"
	);
	c.attach(image(10));
	assert_eq!(
		c.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)),
		ComposerAction::Submit(String::new())
	);
	assert_eq!(
		c.take_attachments().len(),
		1,
		"the turn that starts takes it"
	);

	c.attach(image(10));
	c.insert_paste("what is this?");
	c.clear();
	assert_eq!(c.attachment_count(), 1, "clearing the text keeps the image");
}
