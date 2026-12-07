//! The edit spec a `patch_lines` call carries: the operation, and a `LineEdit` hunk.

use serde::{Deserialize, Deserializer, Serialize, de};

use crate::workspace::LineAnchor;

/// Strongly-typed line-edit operation mode deserialized via `serde`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditOp {
	#[default]
	Replace,
	#[serde(alias = "substitute")]
	Sub,
	#[serde(alias = "before")]
	InsertBefore,
	#[serde(alias = "after")]
	InsertAfter,
	Append,
	Delete,
}

fn deserialize_opt_anchor<'de, D>(deserializer: D) -> Result<Option<LineAnchor>, D::Error>
where
	D: Deserializer<'de>,
{
	let opt = Option::<String>::deserialize(deserializer)?;
	match opt.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
		None => Ok(None),
		Some(raw) => raw
			.parse::<LineAnchor>()
			.map(Some)
			.map_err(de::Error::custom),
	}
}

/// Strongly-typed atomic hunk specification for [`crate::fs_write::PatchLines`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LineEdit {
	#[serde(default)]
	pub op: EditOp,
	#[serde(default, deserialize_with = "deserialize_opt_anchor")]
	pub start: Option<LineAnchor>,
	#[serde(default, deserialize_with = "deserialize_opt_anchor")]
	pub end: Option<LineAnchor>,
	#[serde(default)]
	pub replacement: Option<String>,
	#[serde(default)]
	pub find: Option<String>,
	#[serde(default)]
	pub replace: Option<String>,
	#[serde(default)]
	pub all: bool,
}
