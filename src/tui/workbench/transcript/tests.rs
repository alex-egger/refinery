use super::*;

fn row(text: &str) -> Vec<Cell> {
	text.chars().map(Cell::from).collect()
}

#[test]
fn transcript_buffer_caps_at_512_rows_and_keeps_newest() {
	let mut buf = TranscriptBuffer::new();
	for i in 0..(TRANSCRIPT_CAP + 10) {
		buf.push(row(&format!("row-{i}")));
	}
	assert_eq!(buf.len(), TRANSCRIPT_CAP);
	let tail = buf.tail_rows(16, TRANSCRIPT_CAP);
	assert_eq!(tail[0], row("row-10"));
	assert_eq!(tail[TRANSCRIPT_CAP - 1], row("row-521"));
}

#[test]
fn split_front_returns_the_oldest_rows_and_keeps_the_rest() {
	let mut buf = TranscriptBuffer::new();
	for text in ["a", "b", "c", "d"] {
		buf.push(row(text));
	}
	let gone = buf.split_front(usize::MAX);
	assert_eq!(gone.len(), 4);
	assert!(buf.split_front(3).is_empty());
	assert!(buf.tail_rows(8, 8).is_empty());

	buf.push(row("x"));
	buf.push(row("y"));
	assert_eq!(buf.split_front(1), vec![row("x")]);
	assert_eq!(buf.tail_rows(8, 8), vec![row("y")]);
}

#[test]
fn tail_rows_clip_width_unicode_safely() {
	let mut buf = TranscriptBuffer::new();
	buf.push(row("café 会话"));
	let tail = buf.tail_rows(5, 1);
	assert_eq!(tail.len(), 1);
	assert_eq!(tail[0].len(), 5);
}
