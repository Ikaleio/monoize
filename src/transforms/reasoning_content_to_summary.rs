use crate::transforms::{
    ApplyContext, Phase, Transform, TransformEntry, TransformError, TransformState, UrpData,
};
use crate::urp::{Node, NodeDelta, UrpStreamEvent};
use async_trait::async_trait;
use std::any::Any;
use std::collections::HashSet;

#[derive(Default)]
struct StreamState {
    encrypted_nodes: HashSet<u32>,
}

impl TransformState for StreamState {
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub struct ReasoningContentToSummaryTransform;

#[async_trait]
impl Transform for ReasoningContentToSummaryTransform {
    fn type_id(&self) -> &'static str {
        "reasoning_content_to_summary"
    }

    fn display_name(&self) -> crate::transforms::LocalizedText {
        &[
            ("en", "Reasoning: content to summary"),
            ("zh", "推理：正文转摘要"),
        ]
    }

    fn display_description(&self) -> crate::transforms::LocalizedText {
        &[
            (
                "en",
                "Moves plaintext reasoning content into the reasoning summary field on responses and streams.",
            ),
            ("zh", "在响应与流中将明文推理正文移动到推理摘要字段。"),
        ]
    }

    fn supported_phases(&self) -> &'static [Phase] {
        &[Phase::Response]
    }

    fn init_state(&self) -> Box<dyn TransformState> {
        Box::new(StreamState::default())
    }

    async fn apply(
        &self,
        data: UrpData<'_>,
        mut ctx: ApplyContext<'_>,
    ) -> Result<(), TransformError> {
        match data {
            UrpData::Response(resp) => {
                for node in &mut resp.output {
                    rewrite_reasoning_node(node);
                }
            }
            UrpData::Stream(event) => {
                let stream_state = ctx.state::<StreamState>()?;
                rewrite_stream_reasoning(event, stream_state);
            }
            UrpData::Request(_) => {}
        }
        Ok(())
    }
}

fn rewrite_stream_reasoning(event: &mut UrpStreamEvent, state: &mut StreamState) {
    match event {
        UrpStreamEvent::NodeDelta {
            node_index, delta, ..
        } => {
            let NodeDelta::Reasoning {
                content,
                encrypted,
                summary,
                metadata,
                ..
            } = delta
            else {
                return;
            };
            if encrypted.is_some() {
                state.encrypted_nodes.insert(*node_index);
            }
            if let Some(text) = content.take().filter(|text| !text.is_empty()) {
                *summary = Some(text);
                metadata.summary_as_thinking = true;
            }
        }
        UrpStreamEvent::NodeDone {
            node_index, node, ..
        } => {
            if let Node::Reasoning { encrypted, .. } = node
                && encrypted.is_some()
            {
                state.encrypted_nodes.insert(*node_index);
            }
            rewrite_reasoning_node(node);
        }
        UrpStreamEvent::ResponseDone { output, .. } => {
            for entry in output {
                rewrite_reasoning_node(&mut entry.node);
            }
        }
        _ => {}
    }
}

fn rewrite_reasoning_node(node: &mut Node) {
    let Node::Reasoning {
        content,
        summary,
        metadata,
        ..
    } = node
    else {
        return;
    };
    let Some(text) = content.take() else {
        return;
    };
    if text.is_empty() {
        return;
    }
    *summary = Some(text);
    metadata.summary_as_thinking = true;
}

inventory::submit!(TransformEntry {
    factory: || Box::new(ReasoningContentToSummaryTransform),
});
