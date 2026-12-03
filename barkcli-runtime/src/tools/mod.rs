//! Native tool set (spec §4.3). The set is fixed per session to keep the
//! prompt-cache prefix stable.

pub mod bash;
pub mod fs;
pub mod plan;
pub mod search;
pub mod spill;

use barkcli_kernel::tool::Tool;

use crate::model::ToolSpec;

/// A kernel tool that can also describe itself to the model.
pub trait NativeTool: Tool {
    fn spec(&self) -> ToolSpec;
}
