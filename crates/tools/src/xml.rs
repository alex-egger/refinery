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
pub type Attributes = Vec<(String, String)>;
/// A child that was asked for: its name, its text and its attributes.
pub type Field = (String, String, Attributes);

/// One element that was asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
	pub attributes: Attributes,
	pub fields: Vec<Field>,
}

impl Found {
	/// The text of the first child with that name.
	pub fn text(&self, name: &str) -> &str {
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
pub fn among<'a>(attributes: &'a [(String, String)], name: &str) -> Option<&'a str> {
	attributes
		.iter()
		.find(|(found, _)| found == name)
		.map(|(_, value)| value.as_str())
}

/// Every element named `container`, wherever it is, each with the text of the children named in
/// `fields`. Names are compared as written, prefix included: `w:t` is not `t`.
pub fn children(xml: &str, container: &str, fields: &[&str]) -> Result<Vec<Found>, String> {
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
pub fn passages(xml: &str, container: &str, leaf: &str) -> Result<Vec<String>, String> {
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

/// One element of a document with lists inside it, read flat: every run of text under it with
/// its path from the element, and where each branch that holds text ends.
///
/// A sanctions list is not a feed. An entry holds an `akaList` of `aka` elements, each with a
/// name, and an `addressList` of addresses; [`children`] reads one level, and this one reads
/// them all: `akaList/aka/lastName` twice, with a mark between the two.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tree {
	leaves: Vec<(String, String)>,
}

impl Tree {
	fn len(&self) -> usize {
		self.leaves.len()
	}

	fn push(&mut self, path: String, text: String) {
		self.leaves.push((path, text));
	}

	/// The text at `path`, when there is one.
	pub(crate) fn get(&self, path: &str) -> Option<&str> {
		self.leaves
			.iter()
			.find(|(found, text)| found == path && !text.is_empty())
			.map(|(_, text)| text.as_str())
	}

	/// Every text at `path`, in order.
	pub(crate) fn all(&self, path: &str) -> Vec<&str> {
		self.leaves
			.iter()
			.filter(|(found, text)| found == path && !text.is_empty())
			.map(|(_, text)| text.as_str())
			.collect()
	}

	/// Each element at `parent`, with its paths read from there.
	pub(crate) fn groups(&self, parent: &str) -> Vec<Tree> {
		let under = format!("{parent}/");
		let mut groups = Vec::new();
		let mut open: Option<Tree> = None;
		for (path, text) in &self.leaves {
			if path == parent {
				// The mark at the end of one, after its own leaves.
				if let Some(group) = open.take() {
					groups.push(group);
				}
			} else if let Some(rest) = path.strip_prefix(&under) {
				open.get_or_insert_with(Tree::default)
					.push(rest.to_string(), text.clone());
			}
		}
		if let Some(group) = open.take() {
			groups.push(group);
		}
		groups
	}
}

/// Every element named `container`, wherever it is, each as a [`Tree`]. A name is compared as
/// written, without its prefix. A document that ends with an element open is refused: it was cut
/// short, and what it holds is not known to be whole.
pub fn trees(xml: &str, container: &str) -> Result<Vec<Tree>, String> {
	read(xml, container, true)
}

/// The first element named `container` in a document that is cut short after it, as a list's
/// publish date is read from the first few thousand characters of a list thirty megabytes long.
pub fn first(xml: &str, container: &str) -> Result<Option<Tree>, String> {
	Ok(read(xml, container, false)?.into_iter().next())
}

fn read(xml: &str, container: &str, whole: bool) -> Result<Vec<Tree>, String> {
	let mut reader = Reader::from_str(xml);
	let mut found: Vec<Tree> = Vec::new();
	// The element being read and the depth it is at; under it, the names that are open, how
	// many leaves there were when each opened, and whether each holds another element.
	let mut tree: Option<(usize, Tree)> = None;
	let mut names: Vec<String> = Vec::new();
	let mut written: Vec<usize> = Vec::new();
	let mut branches: Vec<bool> = Vec::new();
	let mut words: Vec<String> = Vec::new();
	let mut depth = 0usize;
	loop {
		let event = match reader.read_event() {
			Ok(event) => event,
			// A document that was cut short may be cut inside a tag: what was whole is kept.
			Err(_) if !whole => break,
			Err(error) => return Err(format!("the XML could not be read: {error}")),
		};
		match event {
			Event::Start(element) => {
				let name = element.name().local_name().as_ref().to_string();
				if tree.is_none() && name == container {
					tree = Some((depth, Tree::default()));
				} else if let Some((at, leaves)) = &mut tree
					&& depth > *at
				{
					flush(&names, &mut words, leaves);
					if let Some(branch) = branches.last_mut() {
						*branch = true;
					}
					names.push(name);
					written.push(leaves.len());
					branches.push(false);
				}
				depth += 1;
			}
			Event::Empty(element) => {
				if tree.is_none() && element.name().local_name().as_ref() == container {
					found.push(Tree::default());
				}
			}
			Event::Text(text) => {
				words.push(text.xml_content(XmlVersion::default()).into_owned())
			}
			Event::CData(text) => words.push(text.into_inner().into_owned()),
			Event::GeneralRef(reference) => words.push(resolved(reference)),
			Event::End(_) => {
				depth -= 1;
				if let Some((_, leaves)) = &mut tree {
					flush(&names, &mut words, leaves);
					let Some(closed) = names.pop() else {
						// The element itself closes.
						if let Some((_, done)) = tree.take() {
							found.push(done);
						}
						continue;
					};
					// The mark carries the whole path, as the leaves do.
					let mut path = names.join("/");
					if !path.is_empty() {
						path.push('/');
					}
					path.push_str(&closed);
					let wrote = written.pop().unwrap_or(0);
					if branches.pop().unwrap_or(false) && leaves.len() > wrote {
						leaves.push(path, String::new());
					}
				}
			}
			Event::Eof => {
				// A document that ends with an element open is not read as if it were whole.
				if whole && depth != 0 {
					return Err("the XML ends with an element left open".to_string());
				}
				break;
			}
			_ => {}
		}
	}
	Ok(found)
}

/// The text read since the last element ended is the leaf that is closing.
fn flush(names: &[String], words: &mut Vec<String>, tree: &mut Tree) {
	let text = one_line(words);
	words.clear();
	if !names.is_empty() && !text.is_empty() {
		tree.push(names.join("/"), text);
	}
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
pub fn one_line(parts: &[String]) -> String {
	plain(&parts.join(" "))
}

/// The text of something with markup in it, on one line.
pub fn without_markup(html: &str) -> String {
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
mod tests;
