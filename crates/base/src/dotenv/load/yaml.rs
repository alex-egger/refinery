//! Reading the variables out of a YAML env file: `.env.yaml` and its spellings.
//!
//! A value is the text it was written as. `PORT: 080` is `080`, `DEBUG: true` is `true` and
//! `KEY: 00123` is `00123`, which is what a variable holds: text. So the file is read as the
//! parser's events, and not as the values a loader resolves scalars into, where those three are
//! a number, a boolean and another number.
//!
//! What counts is a mapping of names to values, and such a mapping under `env` or
//! `environment`, whose entries stand over the top level's. A name that is not a variable's is
//! passed over, and so is a value that is a list, a mapping, or nothing at all. Only the first
//! document is read.

use std::collections::HashMap;

use yaml_rust2::Event;
use yaml_rust2::parser::Parser;
use yaml_rust2::scanner::TScalarStyle;

use super::parse::is_variable_name;

/// Nesting deeper than this is read past and comes back as nothing. An env file is two
/// mappings deep, and a file that nests further is read for what it holds and not kept whole.
/// (The parser keeps a limit of its own, well above this, and refuses a file nested past it.)
const MAX_DEPTH: usize = 16;

/// The variables in the file. A file that is not valid YAML is an error saying where it stops
/// being so, and so is a first document that is a list or a single value.
pub(super) fn parse_yaml(text: &str) -> Result<HashMap<String, String>, String> {
	let root = first_document(text)?;
	let Node::Map(entries) = &root else {
		return if matches!(root, Node::Nothing) {
			Ok(HashMap::new())
		} else {
			Err("it is not a mapping of names to values".to_string())
		};
	};
	let mut vars = HashMap::new();
	// The entries under `env` are where the file says its variables are, so they stand over the
	// top level's.
	for (name, under) in entries {
		if let (Node::Text(name), Node::Map(under)) = (name, under)
			&& matches!(name.as_str(), "env" | "environment")
		{
			take(&mut vars, under);
		}
	}
	take(&mut vars, entries);
	Ok(vars)
}

/// Put the entries that are a variable's name and a value into `vars`. The first value for a
/// name is the one kept.
fn take(vars: &mut HashMap<String, String>, entries: &[(Node, Node)]) {
	for (name, value) in entries {
		if let (Node::Text(name), Node::Text(value)) = (name, value)
			&& is_variable_name(name)
		{
			vars.entry(name.clone()).or_insert_with(|| value.clone());
		}
	}
}

/// The root of the first document, or [`Node::Nothing`] for a file that holds none.
fn first_document(text: &str) -> Result<Node, String> {
	let mut parser = Parser::new_from_str(text);
	let mut anchors = HashMap::new();
	let mut root = Node::Nothing;
	loop {
		match next(&mut parser)? {
			Event::StreamStart | Event::DocumentStart => {}
			// The first document is the file. A second one is left where it is.
			Event::DocumentEnd | Event::StreamEnd => break,
			event => root = read(event, &mut parser, &mut anchors, 0)?,
		}
	}
	Ok(root)
}

/// The next event off the parser, as a sentence when the file stops being YAML.
fn next(parser: &mut Parser<core::str::Chars<'_>>) -> Result<Event, String> {
	parser
		.next_token()
		.map(|(event, _)| event)
		.map_err(|error| error.to_string())
}

/// The node that begins with `event`, reading what follows it off the parser. An anchor is
/// remembered by its id, so that an alias to it comes back as the same node.
fn read(
	event: Event,
	parser: &mut Parser<core::str::Chars<'_>>,
	anchors: &mut HashMap<usize, Node>,
	depth: usize,
) -> Result<Node, String> {
	match event {
		Event::Scalar(text, style, anchor, _) => {
			let node = if style == TScalarStyle::Plain && is_nothing(&text) {
				Node::Nothing
			} else {
				Node::Text(text)
			};
			remember(anchors, anchor, &node);
			Ok(node)
		}
		Event::Alias(id) => Ok(anchors.get(&id).cloned().unwrap_or(Node::Nothing)),
		Event::MappingStart(anchor, _) if depth < MAX_DEPTH => {
			let mut entries = Vec::new();
			loop {
				let event = next(parser)?;
				if matches!(event, Event::MappingEnd) {
					break;
				}
				let name = read(event, parser, anchors, depth + 1)?;
				let value = read(next(parser)?, parser, anchors, depth + 1)?;
				entries.push((name, value));
			}
			let node = Node::Map(entries);
			remember(anchors, anchor, &node);
			Ok(node)
		}
		Event::SequenceStart(anchor, _) if depth < MAX_DEPTH => {
			let mut items = Vec::new();
			loop {
				let event = next(parser)?;
				if matches!(event, Event::SequenceEnd) {
					break;
				}
				items.push(read(event, parser, anchors, depth + 1)?);
			}
			let node = Node::List(items);
			remember(anchors, anchor, &node);
			Ok(node)
		}
		Event::MappingStart(..) | Event::SequenceStart(..) => {
			read_past(parser)?;
			Ok(Node::Nothing)
		}
		Event::MappingEnd | Event::SequenceEnd => {
			Err("a value ends where none began".to_string())
		}
		Event::StreamStart | Event::StreamEnd | Event::DocumentStart | Event::DocumentEnd => {
			Err("the file ends inside a value".to_string())
		}
		Event::Nothing => Err("the file ends inside a value".to_string()),
	}
}

/// Read a collection the rest of the way, whatever is in it.
fn read_past(parser: &mut Parser<core::str::Chars<'_>>) -> Result<(), String> {
	let mut open = 1;
	while open > 0 {
		match next(parser)? {
			Event::MappingStart(..) | Event::SequenceStart(..) => open += 1,
			Event::MappingEnd | Event::SequenceEnd => open -= 1,
			_ => {}
		}
	}
	Ok(())
}

/// Whether a plain scalar says there is nothing here: empty, `~`, or `null` in any of its
/// spellings.
fn is_nothing(text: &str) -> bool {
	matches!(text, "" | "~" | "null" | "Null" | "NULL")
}

fn remember(anchors: &mut HashMap<usize, Node>, id: usize, node: &Node) {
	if id != 0 {
		anchors.insert(id, node.clone());
	}
}

/// One node of the document, as far as a variable is concerned.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
	/// A scalar as it was written.
	Text(String),
	/// An empty value, `~` or `null`: nothing to put in a variable.
	Nothing,
	Map(Vec<(Node, Node)>),
	List(Vec<Node>),
}

#[cfg(test)]
mod tests;
