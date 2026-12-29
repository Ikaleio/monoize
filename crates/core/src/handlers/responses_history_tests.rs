use super::*;
use crate::urp::{
    Kind, Node, Protocol, Role, Shared, Source, StreamedNode, Transcript,
    codec::responses::read_items,
};

/// Retention and the client keep the upstream id; the minted id is a fallback.
const UPSTREAM_ID: &str = "upstream-id";

fn channel(provider: &str) -> FileScope {
    FileScope {
        protocol: Protocol::Responses,
        provider_id: Some(provider.into()),
        channel_id: Some(format!("channel-{provider}")),
        credential_scope: Some(format!("credential-{provider}")),
    }
}

fn context(input: &Transcript) -> HistoryContext {
    HistoryContext {
        cache: Arc::default(),
        id: "resp_history_test".into(),
        scope: "tenant".into(),
        previous_id: None,
        asked: Some(input.clone()),
        input: None,
        channel: Some(channel("A")),
        ws_turn: None,
        public_id: None,
        finished: None,
    }
}

fn file_input() -> Transcript {
    let mut input = read_items(vec![json!({"role": "user", "content": [
        {"type": "input_file", "file_id": "file-input"},
        {"type": "input_text", "text": "Read it."}
    ]})]);
    assert!(scope::stamp_scope(&mut input, &channel("A")));
    input
}

fn file_output() -> Transcript {
    read_items(vec![
        json!({"type": "function_call_output", "call_id": "call-1",
        "output": [{"type": "input_file", "file_id": "file-output"}]}),
    ])
}

fn answer(output: Transcript) -> Response {
    Response {
        head: Head {
            id: UPSTREAM_ID.into(),
            ..Head::default()
        },
        output,
        end: End::new(Status::Completed),
    }
}

fn stored(cache: &std::sync::Mutex<ResponseHistoryStore>) -> Option<Transcript> {
    cache.lock().unwrap().entries.get(UPSTREAM_ID)?.load()
}

#[test]
fn a_stored_turn_keeps_the_files_of_its_channel() {
    let mut history = context(&file_input());
    let cache = history.cache.clone();
    let mut response = answer(file_output());
    history.response(&mut response);
    history.commit();
    assert_eq!(response.head.id, UPSTREAM_ID);

    let mut expected = file_input();
    expected.append(response.output);
    let stored = stored(&cache).unwrap();
    assert_eq!(stored, expected);
    let scopes = scope::of_transcript(&stored);
    assert_eq!(scopes, [&channel("A"), &channel("A")]);
}

#[test]
fn a_file_of_another_channel_never_enters_the_history() {
    let mut history = context(&file_input());
    let cache = history.cache.clone();
    let mut response = answer(file_output());
    scope::stamp_scope(&mut response.output, &channel("B"));
    history.response(&mut response);
    history.commit();
    assert!(stored(&cache).is_none());
    assert_eq!(scope::of_transcript(&response.output), [&channel("B")]);
}

#[test]
fn a_failed_answer_gets_its_id_and_is_not_kept() {
    let mut history = context(&file_input());
    let cache = history.cache.clone();
    let mut response = answer(file_output());
    response.head.id.clear();
    response.end.status = Status::Failed;
    history.response(&mut response);
    history.commit();
    assert_eq!(response.head.id, "resp_history_test");
    assert!(cache.lock().unwrap().entries.is_empty());
}

#[test]
fn a_file_inside_of_a_document_keeps_its_scope() {
    let mut input = crate::urp::codec::messages::decode_request(json!({
        "model": "test-model", "max_tokens": 1, "messages": [{"role": "user", "content": [
            {"type": "document", "source": {"type": "content", "content": [
                {"type": "image", "source": {"type": "file", "file_id": "file-nested"}}
            ]}}
        ]}]
    }))
    .unwrap()
    .input;
    let channel = FileScope {
        protocol: Protocol::Messages,
        ..channel("A")
    };
    assert!(scope::stamp_scope(&mut input, &channel));
    let mut history = context(&input);
    let cache = history.cache.clone();
    history.set_channel(channel.clone());
    history.response(&mut answer(Transcript::new(
        [],
        [Node::text(Role::Assistant, "done")],
    )));
    history.commit();
    assert_eq!(scope::of_transcript(&stored(&cache).unwrap()), [&channel]);
}

#[test]
fn a_stream_enters_the_history_with_the_commit() {
    let mut history = context(&file_input());
    let cache = history.cache.clone();
    let output = file_output();
    let mut events = [
        EventKind::Start {
            head: Box::new(answer(Transcript::default()).head),
        },
        EventKind::Done {
            messages: output
                .messages
                .into_iter()
                .map(Shared::into_inner)
                .collect(),
            output: output
                .nodes
                .into_iter()
                .map(|node| StreamedNode {
                    index: None,
                    node: node.into_inner(),
                })
                .collect(),
            end: Box::new(End::new(Status::Completed)),
        },
    ]
    .map(StreamEvent::new);
    for event in &mut events {
        history.events(std::slice::from_mut(event));
    }
    assert!(cache.lock().unwrap().entries.is_empty());
    history.commit();
    let stored = stored(&cache).unwrap();
    assert_eq!(scope::of_transcript(&stored).len(), 2);
}

#[test]
fn a_text_on_disk_never_enters_the_history() {
    let marker = format!("~monoize-spool:{}~", "a".repeat(64));
    let nodes = [
        Node::text(Role::User, marker.clone()),
        Node::new(
            Role::User,
            Kind::Media(Box::new(
                serde_json::from_value(json!({"medium": "image", "source": Source::Inline {
                    data: marker,
                }}))
                .unwrap(),
            )),
        ),
    ];
    for node in nodes {
        assert!(PendingInput::new(&Transcript::new([], [node]), None).is_none());
    }
}
