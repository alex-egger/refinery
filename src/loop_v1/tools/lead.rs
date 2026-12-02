use super::{code_context, delegate, find_symbol, fs_read, grep, outline, pdf, web};
use crate::loop_v1::swarm::{EscalateBlocker, orchestrate::SwarmOrchestrate};
use rig::tool::server::{ToolServer, ToolServerHandle};

/// Legacy lead-pack builder retained as the ordering compatibility gate for tool-pack tests.
pub fn build() -> ToolServerHandle {
	ToolServer::new()
		.tool(fs_read::ReadDirectory)
		.tool(fs_read::ReadFile)
		.tool(outline::FileOutline)
		.tool(code_context::CodeContext)
		.tool(grep::Grep)
		.tool(find_symbol::FindSymbol)
		.tool(delegate::DelegateTask)
		.tool(SwarmOrchestrate)
		.tool(EscalateBlocker)
		.tool(web::WebFetch)
		.tool(web::DocsSearch)
		.tool(pdf::PdfRead)
		.run()
}
