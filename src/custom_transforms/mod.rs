//! Scripts that an administrator writes and stores in the `custom_transforms` table. The engine
//! that runs them is [`script`](crate::custom_transforms::script).

pub mod frontmatter;
mod limits;
pub mod script;
mod store;

pub use frontmatter::{
    CUSTOM_TRANSFORM_ID_PREFIX, CustomTransformMeta, CustomTransformVisibility,
    is_valid_custom_transform_id, parse_frontmatter,
};
pub use limits::SandboxLimits;
pub use store::{
    CustomTransformEntry, CustomTransformError, CustomTransformRecord, CustomTransformSnapshot,
    CustomTransformSnapshotHandle, CustomTransformStore, default_config_schema,
};

use crate::custom_transforms::script::Script;
use monoize_core::transforms::Phase;
use monoize_core::transforms::{Rule, Scripts};
use serde_json::Value;
use std::sync::Arc;

impl Scripts for CustomTransformSnapshot {
    fn compile(&self, id: &str, phase: Phase, config: &Value) -> Option<Arc<dyn Rule>> {
        let entry = self.get(id).filter(|entry| entry.phases.contains(&phase))?;
        Some(Arc::new(Script {
            id: entry.id.as_str().into(),
            source: entry.source.clone(),
            config: config.clone(),
        }))
    }
}
