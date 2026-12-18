use crate::transforms::{
    ApplyContext, Phase, Transform, TransformEntry, TransformError, UrpData,
    move_system_to_developer_nodes,
};
use async_trait::async_trait;

pub struct RoleSystemToDeveloperTransform;

#[async_trait]
impl Transform for RoleSystemToDeveloperTransform {
    fn type_id(&self) -> &'static str {
        "role_system_to_developer"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Role: system to developer"),
            ("zh", "角色：system 转 developer"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Rewrites system-role ordinary nodes to the developer role. Inverse of role_developer_to_system.",
            ),
            (
                "zh",
                "将 system 角色的普通节点改写为 developer 角色。与 role_developer_to_system 互逆。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request]
    }

    async fn apply(&self, data: UrpData<'_>, _ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        if let UrpData::Request(req) = data {
            move_system_to_developer_nodes(&mut req.input);
        }
        Ok(())
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(RoleSystemToDeveloperTransform),
});
