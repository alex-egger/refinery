use super::*;

fn note(plan: Plan) -> (&'static str, String, bool) {
	let Plan::Note { title, text, error } = plan else {
		panic!("it would read the clipboard, or drop what waits");
	};
	(title, text, error)
}

#[test]
fn paste_reads_unless_told_to_drop_or_there_is_nothing_an_image_could_go_to() {
	assert_eq!(plan("", Provider::Compatible), Plan::Read);
	assert_eq!(plan("", Provider::OpenAi), Plan::Read);
	assert_eq!(plan("drop", Provider::Compatible), Plan::Drop);
	assert_eq!(plan(" clear ", Provider::Local), Plan::Drop);
	assert_eq!(drop_note(2), "2 dropped: nothing goes with the next prompt");
	assert_eq!(drop_note(0), "there was no image waiting");

	let (title, text, error) = note(plan("image.png", Provider::Compatible));
	assert_eq!(title, "/paste");
	assert!(error);
	assert!(text.ends_with("usage: /paste · /paste drop"), "{text}");

	// The model on this machine reads text only: nothing went wrong, there is just nothing
	// an image could go to.
	let (title, _, error) = note(plan("", Provider::Local));
	assert_eq!(title, "no image");
	assert!(!error);
}
