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
///
/// A tool that says something about its own call — what it cost, say — names the call's
/// context with a `context:` line, as `context: ctx`, and the body reaches it as
/// `&mut ToolContext`: whatever it publishes there rides beside the result to the hooks.
///
/// What a call does is compiled once, in the crate that defines the tool: the compiler compiles
/// an async body again in every crate that awaits it, and a tool is awaited from more than one
/// (the registry, the tool pack, the agent). `call` holds the body behind a trait object, so
/// every other crate compiles only the holding. A `Tool` impl written out by hand gets the same
/// from [`tool_chain!`](crate::tool_chain).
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
	(
		$ty:ty {
			name: $name:literal,
			args: $args:ty,
			description: $desc:expr,
			parameters: $params:expr,
			context: $ctx:ident,
			call: $arg:ident => $body:expr $(,)?
		}
	) => {
		$crate::tool_impl!(
			@expand_with_context $ty, $name, $args, $desc, $params, $ctx, $arg, $body
		);
	};
	(@expand $ty:ty, $name:literal, $args:ty, $desc:expr, $params:expr, $recv:ident, $arg:ident, $body:expr) => {
		$crate::tool_chain!($ty, |$recv, $arg| $body);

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
				$recv.call_chain($arg).await
			}
	}
};
	(@expand_with_context $ty:ty, $name:literal, $args:ty, $desc:expr, $params:expr, $ctx:ident, $arg:ident, $body:expr) => {
		impl $ty {
			#[doc(hidden)]
			fn call_chain<'a>(
				&'a self,
				$ctx: &'a mut ::rig::tool::ToolContext,
				$arg: <$ty as ::rig::tool::Tool>::Args,
			) -> $crate::BoxedFuture<'a, Result<String, ::rig::tool::ToolExecutionError>> {
				::std::boxed::Box::pin(async move { $body })
			}
		}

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
				&self,
				ctx: &mut ::rig::tool::ToolContext,
				args: Self::Args,
			) -> Result<Self::Output, Self::Error> {
				self.call_chain(ctx, args).await
			}
		}
	};
}

/// Gives a tool the one copy of what a call does, when its `Tool` impl is written out by hand.
///
/// The compiler compiles an async body again in every crate that awaits it, and a tool is
/// awaited from more than one. This adds a private `call_chain` method that holds the body
/// behind a trait object, compiled once in the crate that defines the tool; `call` then has
/// one line, `self.call_chain(args).await`.
///
/// ```
/// use refinery_base::tool_chain;
/// use rig::tool::{Tool, ToolContext, ToolExecutionError};
///
/// struct Echo;
///
/// impl Tool for Echo {
///     const NAME: &'static str = "echo";
///     type Error = ToolExecutionError;
///     type Args = String;
///     type Output = String;
///
///     fn description(&self) -> String {
///         "Say it back.".into()
///     }
///
///     fn parameters(&self) -> serde_json::Value {
///         serde_json::json!({ "type": "object" })
///     }
///
///     async fn call(
///         &self,
///         _ctx: &mut ToolContext,
///         args: Self::Args,
///     ) -> Result<Self::Output, Self::Error> {
///         self.call_chain(args).await
///     }
/// }
///
/// tool_chain!(Echo, |self, args| Ok(args));
/// ```
#[macro_export]
macro_rules! tool_chain {
	($ty:ty, |$recv:ident, $arg:ident| $body:expr $(,)?) => {
		impl $ty {
			#[doc(hidden)]
			fn call_chain<'a>(
				&'a $recv,
				$arg: <$ty as ::rig::tool::Tool>::Args,
			) -> $crate::BoxedFuture<'a, Result<String, ::rig::tool::ToolExecutionError>> {
				::std::boxed::Box::pin(async move { $body })
			}
		}
	};
}
