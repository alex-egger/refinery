use super::*;

#[test]
fn the_fetch_line_says_what_is_coming_down_and_how_far() {
	let model = models::find("lfm2.5-vl-450m").expect("the vision model");
	let progress = models::Progress {
		model,
		file: &model.files[6],
		done: 412_000_000,
		total: model.files[6].bytes,
	};
	assert_eq!(
		fetching_line(&progress).to_string(),
		"▍ fetching lfm2.5-vl-450m · model.safetensors · 412 MB of 897 MB · 45%"
	);
}
