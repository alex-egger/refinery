use super::*;

const RSS: &str = r#"<?xml version="1.0"?><rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/"><channel>
<title>Coast Guard &amp; acquisitions</title><link>https://a.test/</link>
<item><title>First &lt;b&gt;item&lt;/b&gt;</title><link>https://a.test/1</link><description><![CDATA[Body with <em>markup</em> & more.]]></description><pubDate>Mon, 01 Dec 2026 10:00:00 GMT</pubDate><guid isPermaLink="false">g-1</guid></item>
<item><title>Second</title><link>https://a.test/2</link><category>Ships</category></item>
</channel></rss>"#;

#[test]
fn the_children_of_each_item_are_read_with_their_text_and_attributes() {
	let items = children(RSS, "item", &["title", "link", "description", "guid"]).unwrap();
	assert_eq!(items.len(), 2);
	assert_eq!(items[0].text("title"), "First <b>item</b>");
	assert_eq!(items[0].text("link"), "https://a.test/1");
	assert_eq!(
		items[0].text("description"),
		"Body with <em>markup</em> & more."
	);
	// A child that was not asked for is not read.
	assert_eq!(items[0].text("pubDate"), "");
	let guid = &items[0].fields[3];
	assert_eq!(guid.0, "guid");
	assert_eq!(
		guid.2,
		vec![("isPermaLink".to_string(), "false".to_string())]
	);
	assert_eq!(items[1].text("description"), "");
	assert_eq!(items[1].text("title"), "Second");

	let channel = children(RSS, "channel", &["title", "link"]).unwrap();
	assert_eq!(channel.len(), 1);
	assert_eq!(channel[0].text("title"), "Coast Guard & acquisitions");
	assert!(children(RSS, "entry", &["title"]).unwrap().is_empty());
}

#[test]
fn an_atom_entry_is_read_by_its_names_with_the_prefix_left_out() {
	let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><title>One</title>
<link rel="alternate" href="https://a.test/1"/><link rel="self" href="https://a.test/1?self"/>
<summary>Sum</summary><content type="html">&lt;p&gt;Body&lt;/p&gt;</content><updated>2026-12-01T10:00:00Z</updated></entry></feed>"#;
	let entries = children(
		atom,
		"entry",
		&["title", "link", "summary", "content", "updated"],
	)
	.unwrap();
	assert_eq!(entries.len(), 1);
	let links: Vec<_> = entries[0]
		.fields
		.iter()
		.filter(|(name, ..)| name == "link")
		.collect();
	assert_eq!(links.len(), 2);
	assert_eq!(links[0].2[0], ("rel".to_string(), "alternate".to_string()));
	assert_eq!(
		links[0].2[1],
		("href".to_string(), "https://a.test/1".to_string())
	);
	assert_eq!(entries[0].text("content"), "<p>Body</p>");
	assert_eq!(entries[0].text("updated"), "2026-12-01T10:00:00Z");
}

#[test]
fn a_broken_document_is_refused_and_not_looped_on() {
	assert!(children("<a><b>", "a", &["b"]).is_err());
	assert!(trees("<a><b>", "a").is_err());
}

/// The start of a long document is read on its own, and what it does not hold is not found.
#[test]
fn the_first_of_a_cut_document_is_read() {
	let long = format!("<list>{}</list>", "<e><n>x</n></e>".repeat(500));
	// The same text, cut short, is not a whole document.
	assert!(trees(&long[..1_000], "e").is_err());
	let head = &long[..200];
	assert_eq!(first(head, "e").unwrap().unwrap().get("n"), Some("x"));
	// A cut inside a tag ends the reading; what was whole is kept.
	let cut = first("<list><e><n>x</n></e><e><n", "e").unwrap();
	assert_eq!(cut.unwrap().get("n"), Some("x"));
	// A cut inside the element, or before it, finds nothing.
	assert!(first("<list><e><n>x</n>", "e").unwrap().is_none());
	assert!(first("<list>", "e").unwrap().is_none());
}

#[test]
fn an_entry_with_lists_inside_is_read_flat_with_a_mark_between_repeats() {
	let list = r#"<sdnList><publshInformation><Publish_Date>12/02/2026</Publish_Date></publshInformation>
<sdnEntry><uid>36</uid><lastName>AEROCARIBBEAN AIRLINES</lastName><sdnType>Entity</sdnType>
<programList><program>CUBA</program><program>OTHER</program></programList>
<akaList><aka><type>a.k.a.</type><lastName>AERO-CARIBBEAN</lastName></aka><aka><lastName>Caribbean &amp; Co</lastName></aka></akaList>
<addressList><address><city>Havana</city><country>Cuba</country></address></addressList></sdnEntry>
<sdnEntry><uid>37</uid><lastName>EMPTY LISTS</lastName><akaList/></sdnEntry></sdnList>"#;
	let entries = trees(list, "sdnEntry").unwrap();
	assert_eq!(entries.len(), 2);
	assert_eq!(entries[0].get("lastName"), Some("AEROCARIBBEAN AIRLINES"));
	assert_eq!(entries[0].get("city"), None, "a path is from the entry");
	assert_eq!(entries[0].all("programList/program"), ["CUBA", "OTHER"]);
	let akas = entries[0].groups("akaList/aka");
	assert_eq!(akas.len(), 2);
	assert_eq!(akas[0].get("type"), Some("a.k.a."));
	assert_eq!(akas[0].get("lastName"), Some("AERO-CARIBBEAN"));
	assert_eq!(akas[1].get("lastName"), Some("Caribbean & Co"));
	let addresses = entries[0].groups("addressList/address");
	assert_eq!(addresses.len(), 1);
	assert_eq!(addresses[0].get("city"), Some("Havana"));
	assert_eq!(addresses[0].get("country"), Some("Cuba"));
	assert!(entries[1].groups("akaList/aka").is_empty());
	assert!(trees("<a/>", "a").unwrap() == [Tree::default()]);
	// A prefix is left out of the path.
	let prefixed = trees("<a><c:x>1</c:x><c:y><c:z>2</c:z></c:y></a>", "a").unwrap();
	assert_eq!(prefixed[0].get("x"), Some("1"));
	assert_eq!(prefixed[0].get("y/z"), Some("2"));
	assert_eq!(
		trees(list, "publshInformation").unwrap()[0].get("Publish_Date"),
		Some("12/02/2026")
	);
}

#[test]
fn the_runs_of_a_paragraph_come_together_in_one_line() {
	let docx = r#"<w:document><w:body><w:p><w:r><w:t>Hello </w:t></w:r><w:r><w:t xml:space="preserve">world.</w:t></w:r></w:p><w:p><w:r><w:t>Second &amp; last</w:t></w:r></w:p></w:body></w:document>"#;
	assert_eq!(
		passages(docx, "w:p", "w:t").unwrap(),
		vec!["Hello world.", "Second & last"]
	);
	assert!(passages(docx, "a:p", "a:t").unwrap().is_empty());
}

#[test]
fn markup_comes_out_and_entities_are_read() {
	assert_eq!(
		without_markup("A <b>bold</b> <span class=\"x\">thing</span>&amp; more.\n"),
		"A bold thing& more."
	);
	assert_eq!(one_line(&["  a ".to_string(), " b\n".to_string()]), "a b");
	assert_eq!(plain("&amp; &lt; &gt;"), "& < >");
	assert_eq!(plain("&amp; &lt; &unknown;"), "&amp; &lt; &unknown;");
}
