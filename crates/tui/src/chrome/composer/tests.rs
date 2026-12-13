use super::*;

#[test]
fn queued_prompt_rows_are_plain_and_capped() {
	let queued: Vec<String> = (0..5).map(|i| format!("prompt {i}")).collect();
	let lines = build_queued_prompt_lines(&queued, 80);

	assert_eq!(lines.len(), 4);
	assert!(lines[3].to_string().contains("+2 more queued"));
	assert!(!lines.iter().any(|l| l.to_string().contains('\n')));
}
