//! Reading XML without a model of a document: one pass, the text of the elements named.
//!
//! A feed, an Office file, a sanctions list and an arXiv answer are read with the same two
//! questions: which elements are the items, and which of their children hold the text.

use std::borrow::Cow;

use quick_xml::{
	Reader, XmlVersion,
	escape::{resolve_predefined_entity, unescape},
	events::{BytesRef, Event},
	name::QName,
};

/// Attributes as written, by name (`href`, `rel`).
pub(crate) type Attributes = Vec<(String, String)>;
/// A child that was asked for: its name, its text and its attributes.
pub(crate) type Field = (String, String, Attributes);

/// One element that was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
	pub attributes: Attributes,
	pub fields: Vec<Field>,
}

impl Found {
	/// The text of the first child with that name.
	pub(crate) fn text(&self, name: &str) -> &str {
		self.fields
			.iter()
			.find(|(found, ..)| found == name)
			.map(|(_, text, ..)| text.as_str())
			.unwrap_or("")
	}

	/// The first child named `name`.
	pub(crate) fn first(&self, name: &str) -> Option<&Field> {
		self.fields.iter().find(|(found, ..)| found == name)
	}

	/// The first child named `name` whose attribute `of` has the value `value`: an Atom link by
	/// its `rel`.
	pub(crate) fn child(&self, name: &str, of: &str, value: &str) -> Option<&Field> {
		self.fields.iter().find(|(found, _, attributes)| {
			found == name && among(attributes, of) == Some(value)
		})
	}
}

/// The value of an attribute, by name as written.
pub(crate) fn among<'a>(attributes: &'a [(String, String)], name: &str) -> Option<&'a str> {
	attributes
		.iter()
		.find(|(found, _)| found == name)
		.map(|(_, value)| value.as_str())
}

/// Every element named `container`, wherever it is, each with the text of the children named in
/// `fields`. Names are compared as written, prefix included: `w:t` is not `t`.
pub(crate) fn children(
	xml: &str,
	container: &str,
	fields: &[&str],
) -> Result<Vec<Found>, String> {
	let mut reader = Reader::from_str(xml);
	let mut found: Vec<Found> = Vec::new();
	// How many elements are open, the item among them, and the child of the item being read.
	let mut depth = 0usize;
	let mut item: Option<(usize, Found)> = None;
	let mut child: Option<Child> = None;
	loop {
		let event = reader
			.read_event()
			.map_err(|error| format!("the XML could not be read: {error}"))?;
		match event {
			Event::Start(element) => {
				let name = named(element.name()).to_string();
				let attributes = attributes(element.attributes())?;
				if item.is_none() && name == container {
					item = Some((
						depth,
						Found {
							attributes,
							fields: Vec::new(),
						},
					));
				} else if let Some((at, _)) = &item
					&& depth == *at + 1
					&& child.is_none()
					&& fields.contains(&name.as_str())
				{
					child = Some(Child {
						name,
						attributes,
						text: String::new(),
					});
				}
				depth += 1;
			}
			Event::Empty(element) => {
				let name = named(element.name()).to_string();
				let attributes = attributes(element.attributes())?;
				if item.is_none() && name == container {
					found.push(Found {
						attributes,
						fields: Vec::new(),
					});
				} else if let Some((at, item)) = &mut item
					&& depth == *at + 1
					&& child.is_none()
					&& fields.contains(&name.as_str())
				{
					item.fields.push((name, String::new(), attributes));
				}
			}
			Event::Text(text) => {
				if let Some(child) = &mut child {
					child
						.text
						.push_str(&text.xml_content(XmlVersion::default()));
				}
			}
			Event::CData(text) => {
				if let Some(child) = &mut child {
					child.text.push_str(&text.into_inner());
				}
			}
			Event::GeneralRef(reference) => {
				if let Some(child) = &mut child {
					child.text.push_str(&resolved(reference));
				}
			}
			Event::End(_) => {
				depth -= 1;
				if let Some(child) = child.take() {
					if let Some((_, item)) = &mut item {
						item.fields.push((
							child.name,
							child.text.trim().to_string(),
							child.attributes,
						));
					}
				} else if item.as_ref().is_some_and(|(at, _)| depth == *at)
					&& let Some((_, item)) = item.take()
				{
					found.push(item);
				}
			}
			Event::Eof => {
				// A document that ends with an element open is not read as if it were whole.
				if depth != 0 {
					return Err("the XML ends with an element left open".to_string());
				}
				break;
			}
			_ => {}
		}
	}
	Ok(found)
}

struct Child {
	name: String,
	attributes: Vec<(String, String)>,
	text: String,
}

/// For each element named `container`, the text of every `leaf` inside it, as one line. A
/// paragraph of a Word file is its `w:t` runs; a line of a slide is its `a:t` runs.
pub(crate) fn passages(xml: &str, container: &str, leaf: &str) -> Result<Vec<String>, String> {
	let mut reader = Reader::from_str(xml);
	let mut passages = Vec::new();
	// How many of the containers are open, and whether a leaf is.
	let mut open = 0usize;
	let mut in_leaf = false;
	let mut words: Vec<String> = Vec::new();
	loop {
		let event = reader
			.read_event()
			.map_err(|error| format!("the XML could not be read: {error}"))?;
		match event {
			Event::Start(element) => match named(element.name()) {
				name if name == container => open += 1,
				name if name == leaf && open > 0 => in_leaf = true,
				_ => {}
			},
			Event::Text(text) => {
				if in_leaf {
					words.push(text.xml_content(XmlVersion::default()).into_owned());
				}
			}
			Event::CData(text) => {
				if in_leaf {
					words.push(text.into_inner().into_owned());
				}
			}
			Event::GeneralRef(reference) => {
				if in_leaf {
					words.push(resolved(reference));
				}
			}
			Event::End(element) => match named(element.name()) {
				name if name == leaf => in_leaf = false,
				name if name == container && open > 0 => {
					open -= 1;
					if open == 0 {
						passages.push(one_line(&words));
						words.clear();
					}
				}
				_ => {}
			},
			Event::Eof => {
				if open != 0 {
					return Err("the XML ends with an element left open".to_string());
				}
				break;
			}
			_ => {}
		}
	}
	Ok(passages)
}

fn named(name: QName<'_>) -> &str {
	name.into_inner()
}

/// What a reference stands for: one of XML's own names, a character reference, or, for one that
/// is not defined anywhere, the reference as it was written.
fn resolved(reference: BytesRef<'_>) -> String {
	if let Some(entity) = resolve_predefined_entity(&reference) {
		return entity.to_string();
	}
	match reference.resolve_char_ref() {
		Ok(Some(character)) => character.to_string(),
		_ => format!("&{};", reference.as_ref()),
	}
}

/// Runs of whitespace folded, and the entity references read as what they stand for. One that
/// is not defined leaves all of them as they were written.
pub(crate) fn one_line(parts: &[String]) -> String {
	plain(&parts.join(" "))
}

/// The text of something with markup in it, on one line.
pub(crate) fn without_markup(html: &str) -> String {
	let mut text = String::with_capacity(html.len());
	let mut in_tag = false;
	for c in html.chars() {
		match c {
			'<' => in_tag = true,
			'>' => in_tag = false,
			_ if !in_tag => text.push(c),
			_ => {}
		}
	}
	plain(&text)
}

fn plain(text: &str) -> String {
	let text = unescape(text).unwrap_or(Cow::Borrowed(text));
	text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The element's attributes as written.
fn attributes(
	list: quick_xml::events::attributes::Attributes<'_>,
) -> Result<Vec<(String, String)>, String> {
	list.map(|attribute| {
		let attribute =
			attribute.map_err(|error| format!("an attribute could not be read: {error}"))?;
		// As written, with the entity references read; one that is not defined leaves the rest.
		let value = unescape(&attribute.value).unwrap_or(Cow::Borrowed(&attribute.value));
		Ok((named(attribute.key).to_string(), value.into_owned()))
	})
	.collect()
}

#[cfg(test)]
mod tests {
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
}
