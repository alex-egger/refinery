//! `library_add`: a file of the workspace kept as a dated source, to cite as S12.

use refinery_base::tool_impl;
use rig::tool::ToolExecutionError;
use serde::Deserialize;
use serde_json::json;

use super::xlsx::{Kind, could_not_read, units};
use crate::web;
use crate::workspace::{display_relative, resolve_workspace_path};
use refinery_memory::{NewSource, Origin, Store, closed_reason, open_store};

#[derive(Debug, Clone, Deserialize)]
pub struct LibraryAddArgs {
	/// A file in the workspace, by its path.
	pub file: String,
}

pub struct LibraryAdd;

tool_impl! {
	LibraryAdd {
		name: "library_add",
		args: LibraryAddArgs,
		description: "Keep a file of the workspace as a dated source with a number, to cite as [S12]: a PDF by page, a Word file by paragraph, a PowerPoint by slide, a spreadsheet by sheet, or a text file. A site that refuses scripts can be saved and kept this way.",
		parameters: json!({"type":"object","required":["file"],"properties":{
					"file":{"type":"string","description":"A pdf, docx, pptx, xlsx, txt or md file in the workspace, at most 16 MiB"}
				}}),
		call: args => {
			let store = open_store().ok_or_else(|| ToolExecutionError::other(closed_reason()))?;
					add_in(&args, &store).await
		},
	}
}

/// The tool's answer for one store, so a test can give its own.
pub async fn add_in(
	args: &LibraryAddArgs,
	store: &Store,
) -> Result<String, ToolExecutionError> {
	let path = resolve_workspace_path(&args.file)?;
	if !path.is_file() {
		return Err(ToolExecutionError::other(format!(
			"{} is not a file",
			args.file.trim()
		)));
	}
	let kind = Kind::of(&path).ok_or_else(|| {
		ToolExecutionError::other("the library takes a pdf, docx, pptx, xlsx, txt or md file")
	})?;
	let size = std::fs::metadata(&path)
		.map_err(|e| {
			ToolExecutionError::other(format!("{} could not be read: {e}", args.file.trim()))
		})?
		.len();
	if size > kind.cap() {
		return Err(ToolExecutionError::other(format!(
			"{} is {size} bytes; a {} file is at most {}",
			args.file.trim(),
			kind.name(),
			kind.cap()
		)));
	}
	let relative = display_relative(&path);
	let bytes = std::fs::read(&path).map_err(|e| {
		ToolExecutionError::other(format!("{} could not be read: {e}", relative))
	})?;
	let sha256 = web::hex(&bytes);
	// The same file as it was kept is the same source.
	if let Some(kept) = store
		.library_file(&relative, &sha256)
		.await
		.map_err(could_not_read)?
	{
		return Ok(format!(
			"library_add: [S{}] {} · {relative} · {} · already kept as it is\n",
			kept.id,
			kept.title,
			kind.name()
		));
	}
	let (units, what) = units(kind, &bytes)?;
	if units.iter().all(|unit| unit.text.trim().is_empty()) {
		return Err(ToolExecutionError::other(format!(
			"{relative} has no text to keep: a scanned {} needs a picture read first",
			kind.name()
		)));
	}
	let title = path.file_stem().map_or_else(
		|| relative.clone(),
		|stem| stem.to_string_lossy().into_owned(),
	);
	let id = store
		.put(&NewSource {
			url: &relative,
			final_url: &relative,
			origin: Origin::Library,
			published_at: "",
			path: &relative,
			title: &title,
			content_type: kind.mime(),
			sha256,
			status: 200,
			bytes: size,
			units,
		})
		.await
		.map_err(could_not_read)?;
	Ok(format!(
		"library_add: [S{id}] {title} · {relative} · {} · {what} · cite it as [S{id}]\n",
		kind.name()
	))
}

#[cfg(test)]
mod tests;
