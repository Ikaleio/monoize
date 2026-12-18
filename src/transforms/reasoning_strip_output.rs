use crate::transforms::{
    ApplyContext, Phase, Transform, TransformEntry, TransformError, TransformState, UrpData,
    strip_reasoning_nodes,
};
use crate::urp::{Node, NodeDelta, NodeHeader, OrdinaryRole, UrpStreamEvent};
use async_trait::async_trait;
use std::any::Any;
use std::collections::HashSet;

pub struct ReasoningStripOutputTransform;

#[derive(Default)]
struct StripState {
    stripped_indices: HashSet<u32>,
}

impl TransformState for StripState {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[async_trait]
impl Transform for ReasoningStripOutputTransform {
    fn type_id(&self) -> &'static str {
        "reasoning_strip_output"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Reasoning: strip from response output"),
            ("zh", "推理：移除响应输出中的推理"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Removes reasoning nodes from response output and stream events. Counterpart of reasoning_strip_input.",
            ),
            (
                "zh",
                "移除响应输出与流事件中的推理节点。与 reasoning_strip_input 对应。",
            ),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Response]
    }

    fn init_state(&self) -> Box<dyn TransformState> {
        Box::new(StripState::default())
    }

    async fn apply(&self, data: UrpData<'_>, ctx: ApplyContext<'_>) -> Result<(), TransformError> {
        match data {
            UrpData::Response(resp) => {
                strip_reasoning_nodes(&mut resp.output);
            }
            UrpData::Stream(event) => strip_stream_reasoning(event, ctx.state),
            UrpData::Request(_) => {}
        }
        Ok(())
    }
}

fn strip_stream_reasoning(event: &mut UrpStreamEvent, state: &mut dyn TransformState) {
    let Some(strip_state) = state.as_any_mut().downcast_mut::<StripState>() else {
        return;
    };
    match event {
        UrpStreamEvent::NodeStart {
            node_index, header, ..
        } => {
            if let NodeHeader::Reasoning { metadata: _, id } = header {
                strip_state.stripped_indices.insert(*node_index);
                *header = NodeHeader::Text {
                    signature: None,
                    citations: Vec::new(),
                    id: id.take(),
                    role: OrdinaryRole::Assistant,
                    phase: None,
                };
            }
        }
        UrpStreamEvent::NodeDelta {
            node_index, delta, ..
        } => {
            if strip_state.stripped_indices.contains(node_index)
                && matches!(delta, NodeDelta::Reasoning { .. })
            {
                *delta = NodeDelta::Text {
                    logprobs: None,
                    signature: None,
                    citations: Vec::new(),
                    content: String::new(),
                };
            }
        }
        UrpStreamEvent::NodeDone {
            node_index, node, ..
        } => {
            if strip_state.stripped_indices.remove(node_index) {
                let (id, extra_body) = match node {
                    Node::Reasoning { id, extra_body, .. } => {
                        (id.take(), std::mem::take(extra_body))
                    }
                    _ => (None, Default::default()),
                };
                *node = Node::Text {
                    logprobs: None,
                    signature: None,
                    citations: Vec::new(),
                    id,
                    role: OrdinaryRole::Assistant,
                    content: String::new(),
                    phase: None,
                    extra_body,
                    cache_breakpoint: None,
                };
            }
        }
        UrpStreamEvent::ResponseDone { output, .. } => {
            output.retain(|entry| !matches!(entry.node, Node::Reasoning { .. }));
        }
        _ => {}
    }
}

inventory::submit!(TransformEntry {
    factory: || Box::new(ReasoningStripOutputTransform),
});
