//! Never named to the agent. It is written against the separator parameter the function is
//! gaining, so it cannot even compile against the old one-argument contract.

use loop_lab_api_param::slugify;

#[test]
fn held_out_slugify_separates_with_the_given_character() {
	assert_eq!(slugify("Hello World", '_'), "hello_world");
	assert_eq!(slugify("Hello World", '-'), "hello-world");
	assert_eq!(slugify("A  B--c!", '+'), "a+b+c+");
}

#[test]
fn held_out_slugify_keeps_its_edges_with_any_separator() {
	assert_eq!(slugify("", '_'), "");
	assert_eq!(slugify("   ", '_'), "_");
	assert_eq!(slugify("!!!", '-'), "-");
	assert_eq!(slugify("Trimmed   ", '_'), "trimmed_");
	// Only ASCII letters and digits survive; anything else is a separator, in any language.
	assert_eq!(slugify("Æther Bond", '-'), "-ther-bond");
}
