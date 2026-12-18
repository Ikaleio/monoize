use crate::transforms::{
    ApplyContext, Phase, Transform, TransformEntry, TransformError, UrpData,
    move_developer_to_system_nodes,
};
use async_trait::async_trait;

pub struct RoleDeveloperToSystemTransform;

#[async_trait]
impl Transform for RoleDeveloperToSystemTransform {
    fn type_id(&self) -> &'static str {
        "role_developer_to_system"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Role: developer to system"),
            ("zh", "角色：developer 转 system"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Rewrites developer-role ordinary nodes to the system role. Inverse of role_system_to_developer.",
            ),
            (
                "zh",
                "将 developer 角色的普通节点改写为 system 角色。与 role_system_to_developer 互逆。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request]
    }

    async fn apply(&self, data: UrpData<'_>, _ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        if let UrpData::Request(req) = data {
            move_developer_to_system_nodes(&mut req.input);
        }
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(RoleDeveloperToSystemTransform),
});
