use crate::transforms::{ApplyContext, Phase, Transform, TransformEntry, TransformError, UrpData};
use crate::urp::Node;
use async_trait::async_trait;

pub struct RoleMergeConsecutiveTransform;

#[async_trait]
impl Transform for RoleMergeConsecutiveTransform {
    fn type_id(&self) -> &'static str {
        "role_merge_consecutive"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Role: merge consecutive"),
            ("zh", "角色：合并连续同角色消息"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Merges adjacent ordinary nodes that share the same role without crossing tool results or control nodes.",
            ),
            (
                "zh",
                "合并相邻且角色相同的普通节点，不跨越工具结果或控制节点。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Request]
    }

    async fn apply(&self, data: UrpData<'_>, _ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        if let UrpData::Request(req) = data {
            req.input = merge_same_role_nodes(&req.input);
        }
        Ok(())
    }
}

fn merge_same_role_nodes(nodes: &[Node]) -> Vec<Node> {
    let mut merged: Vec<Node> = Vec::new();
    for node in nodes {
        if let (
            Some(Node::Text {
                role: last_role,
                content: last_content,
                phase: last_phase,
                cache_breakpoint: last_breakpoint,
                extra_body: last_extra,
                ..
            }),
            Node::Text {
                role,
                content,
                phase,
                cache_breakpoint,
                extra_body,
                ..
            },
        ) = (merged.last_mut(), node)
            && last_role == role
            && last_phase == phase
            // ROLE-9: content after a marker must stay outside the cached prefix.
            && last_breakpoint.is_none()
        {
            last_content.push_str(content);
            last_breakpoint.clone_from(cache_breakpoint);
            for (k, v) in extra_body {
                last_extra.entry(k.clone()).or_insert_with(|| v.clone());
            }
            continue;
        }
        merged.push(node.clone());
    }
    merged
}

inventory::submit!(TransformEntry {
    factory: || Box::new(RoleMergeConsecutiveTransform),
});
