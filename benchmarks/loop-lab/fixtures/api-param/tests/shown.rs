use loop_lab_api_param::slugify;

#[test]
fn slugs_the_shown_examples() {
	assert_eq!(slugify("Hello World"), "hello-world");
	assert_eq!(slugify("A  B--c!"), "a-b-c");
	assert_eq!(slugify("Trimmed   "), "trimmed-");
}
