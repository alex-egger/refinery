//! One shape for every `rig::tool::Tool` in the workspace.
//!
//! Every tool here states the same five facts: the name the model sees, the args type, the
//! description, the JSON schema, and what a call does. Written out as a trait impl, eighteen
//! lines of ceremony surround those five facts, and fifty-seven copies of it drifted in small
//! ways. This macro keeps the facts and drops the ceremony, so a tool reads as what it is
//! rather than how it is wired.

/// Implements `rig::tool::Tool` for a struct from its five facts.
///
/// ```
/// use refinery_base::tool_impl;
/// use rig::tool::Tool;
/// use serde::Deserialize;
/// use serde_json::json;
///
/// struct Echo;
///
/// #[derive(Deserialize)]
/// struct EchoArgs {
///     text: String,
/// }
///
/// tool_impl! {
///     Echo {
///         name: "echo",
///         args: EchoArgs,
///         description: "Say the text back.",
///         parameters: json!({ "type": "object", "required": ["text"] }),
///         call: args => Ok(args.text),
///     }
/// }
///
/// assert_eq!(Echo::NAME, "echo");
/// assert_eq!(Echo.description(), "Say the text back.");
/// ```
///
/// `description` is any expression that stringifies, so a plain literal is the usual case.
/// `parameters` is any expression yielding a `serde_json::Value` — `json!` by default, or a
/// block when the schema is built from locals. `call` binds the deserialized args to the
/// name left of `=>` and runs the expression right of it as the body of `call`.
///
/// A tool that holds state names its receiver too, as `call: (self, args) => ...`, so the body
/// can reach the fields it was built with.
#[macro_export]
macro_rules! tool_impl {
	(
		$ty:ty {
			name: $name:literal,
			args: $args:ty,
			description: $desc:expr,
			parameters: $params:expr,
			call: $arg:ident => $body:expr $(,)?
		}
	) => {
		$crate::tool_impl!(@expand $ty, $name, $args, $desc, $params, self, $arg, $body);
	};
	(
		$ty:ty {
			name: $name:literal,
			args: $args:ty,
			description: $desc:expr,
			parameters: $params:expr,
			call: ($recv:ident, $arg:ident) => $body:expr $(,)?
		}
	) => {
		$crate::tool_impl!(@expand $ty, $name, $args, $desc, $params, $recv, $arg, $body);
	};
	(@expand $ty:ty, $name:literal, $args:ty, $desc:expr, $params:expr, $recv:ident, $arg:ident, $body:expr) => {
		impl ::rig::tool::Tool for $ty {
			const NAME: &'static str = $name;
			type Error = ::rig::tool::ToolExecutionError;
			type Args = $args;
			type Output = String;

			fn description(&self) -> String {
				($desc).to_string()
			}

			fn parameters(&self) -> ::serde_json::Value {
				$params
			}

			async fn call(
				&$recv,
				_ctx: &mut ::rig::tool::ToolContext,
				$arg: Self::Args,
			) -> Result<Self::Output, Self::Error> {
				$body
			}
		}
	};
}
