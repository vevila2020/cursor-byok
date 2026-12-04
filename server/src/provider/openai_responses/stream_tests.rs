use super::*;
use crate::{
    config::ProviderKind,
    model::{ModelRequest, ModelSpec, PromptSpec, ToolDefinition},
};
use futures_util::TryStreamExt;
use std::time::Duration;

async fn replay(model: &str, frames: &[Value]) -> Vec<ModelEvent> {
    let body: String = frames
        .iter()
        .map(|frame| format!("data: {frame}\n\n"))
        .collect();
    let app = axum::Router::new().route(
        "/responses",
        axum::routing::post(move || async {
            (
                [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                body,
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let request_url = format!("http://{}/responses", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let config = ProviderConfig {
        kind: ProviderKind::OpenAiResponses,
        request_url,
        api_key: "test".into(),
        custom_headers: Default::default(),
        max_output_tokens: None,
        request_timeout: Duration::from_secs(5),
        allowed_body_fields: None,
    };
    let provider = OpenAiResponsesProvider::new(
        reqwest::Client::builder().no_proxy().build().unwrap(),
        config,
    );
    let invocation = ModelInvocation {
        call_id: "turn".into(),
        run_id: "run".into(),
        conversation_id: "conversation".into(),
        provider_call_index: 1,
        request: ModelRequest {
            model: ModelSpec::new(model),
            history: vec![],
            prompt: PromptSpec {
                instructions: String::new(),
                tools: vec![
                    ToolDefinition {
                        name: "Read".into(),
                        description: String::new(),
                        parameters: json!({"type":"object"}),
                    },
                    ToolDefinition {
                        name: "Shell".into(),
                        description: String::new(),
                        parameters: json!({
                            "type":"object",
                            "required":["command","description"],
                            "properties":{
                                "command":{"type":"string"},
                                "description":{"type":"string"},
                                "working_directory":{"type":"string"}
                            }
                        }),
                    },
                ],
            },
        },
    };
    let events = provider
        .stream(invocation, Default::default())
        .try_collect()
        .await
        .unwrap();
    server.abort();
    events
}

fn visible_text(events: &[ModelEvent]) -> String {
    events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::TextDelta(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn deepseek_responses_keep_text_and_structured_tools_without_echoed_markup() {
    let arguments = r#"{"path":"src/main.rs"}"#;
    let call =
        json!({"type":"function_call", "name":"Read", "call_id":"read-1", "arguments":arguments});
    let echo = r#"<tool_call>{"name":"Read","arguments":{"path":"src/main.rs"}}"#;
    let mut frames = Vec::new();
    for delta in ["先看入口。\n", "<to", &echo[3..], "</｜｜DSML｜｜ paramet"] {
        frames.push(json!({"type":"response.output_text.delta", "delta":delta}));
    }
    frames.extend([
        json!({"type":"response.output_text.done","text":format!("先看入口。\n{echo}</｜｜DSML｜｜ paramet")}),
        json!({"type":"response.reasoning_text.delta","delta":"核对目录"}),
        json!({"type":"response.reasoning_text.done"}),
        json!({"type":"response.output_item.added","output_index":1,"item":call}),
        json!({"type":"response.function_call_arguments.delta","output_index":1,"delta":arguments}),
        json!({"type":"response.output_item.done","output_index":1,"item":call}),
        json!({"type":"response.output_text.delta","output_index":2,"delta":"er>\n</｜｜DSML｜｜ invoke>\n"}),
        json!({"type":"response.output_text.done","output_index":2,"text":"er>\n</｜｜DSML｜｜ invoke>\n</｜｜DSML｜｜ calls>"}),
        json!({"type":"response.completed"}),
    ]);
    let events = replay("deepseek-v4.1-flash", &frames).await;
    assert_eq!(visible_text(&events), "先看入口。\n");
    assert!(events.contains(&ModelEvent::ThinkingDelta("核对目录".into())));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ModelEvent::ToolCallStart { .. }))
            .count(),
        1
    );
    assert!(events.contains(&ModelEvent::ToolCallStart {
        index: 1,
        call_id: "read-1".into(),
        name: "Read".into()
    }));
    assert!(events.contains(&ModelEvent::ToolCallArgumentsDelta {
        index: 1,
        delta: arguments.into()
    }));
    assert!(events.contains(&ModelEvent::ToolCallEnd { index: 1 }));
    assert_eq!(
        events.last(),
        Some(&ModelEvent::Done(FinishReason::ToolUse))
    );
}

#[tokio::test]
async fn deepseek_preserves_literal_or_unmatched_tool_examples_and_chinese() {
    let literal = r#"<tool_call>{"name":"Read","arguments":{"path":"example.rs"}}</tool_call>"#;
    let call = json!({"type":"function_call","call_id":"real","name":"Read","arguments":r#"{"path":"different.rs"}"#});
    for (model, with_call, ending) in [
        ("deepseek-v4.1-flash", false, "response.completed"),
        ("DeepSeek/DeepSeek-V4.1-Flash", true, "response.incomplete"),
        ("gpt-test", true, "response.completed"),
    ] {
        let mut frames = vec![
            json!({"type":"response.output_text.delta","delta":"比较 x <"}),
            json!({"type":"response.output_text.delta","delta":" y，再看 "}),
            json!({"type":"response.output_text.done","content_index":1,"text":literal}),
        ];
        if with_call {
            frames.push(json!({"type":"response.output_item.done","output_index":1,"item":call}));
        }
        frames.push(json!({"type":ending}));
        let events = replay(model, &frames).await;
        assert_eq!(visible_text(&events), format!("比较 x < y，再看 {literal}"));
        let plain = events
            .iter()
            .filter_map(|e| match e {
                ModelEvent::TextDelta(text) => Some(text.as_str()),
                _ => None,
            })
            .take(2)
            .collect::<String>();
        assert_eq!(plain, "比较 x < y，再看 ");
    }
}

#[tokio::test]
async fn deepseek_removes_snapshot_only_dsml_on_completed_item_eof() {
    let dsml = "<｜｜DSML｜｜calls><｜｜DSML｜｜invoke name=\"Read\"><｜｜DSML｜｜parameter name=\"path\">a.rs</｜｜DSML｜｜parameter></｜｜DSML｜｜invoke></｜｜DSML｜｜calls>";
    let item = json!({"type":"message","content":[
        {"type":"output_text","text":"中文一"},
        {"type":"output_text","text":format!("{dsml}中文二")}
    ]});
    let frames = [
        json!({"type":"response.output_text.delta","output_index":0,"content_index":0,"delta":"中文"}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.output_item.done","output_index":1,"item":{"type":"function_call","name":"Read","call_id":"real","arguments":r#"{"path":"a.rs"}"#}}),
    ];
    let events = replay("deepseek-v4.1-flash", &frames).await;
    assert_eq!(visible_text(&events), "中文一中文二");
    assert_eq!(
        events.last(),
        Some(&ModelEvent::Done(FinishReason::ToolUse))
    );
    let other = replay("gpt-test", &frames).await;
    assert_eq!(visible_text(&other), format!("中文一{dsml}中文二"));
}

#[tokio::test]
async fn deepseek_executes_tool_calls_returned_as_text_instead_of_function_events() {
    let arguments = json!({
        "command": "Get-ChildItem -Force",
        "description": "List project files",
        "working_directory": "C:\\workspace"
    });
    let echoed_call = format!(
        "<tool_call>{}</｜｜DSML｜｜ parameter>\n</｜｜DSML｜｜ invoke>\n</｜｜DSML｜｜ calls>",
        json!({"name":"Shell","arguments":arguments})
    );
    let response_text = format!("我先检查项目目录。\n{echoed_call}");
    let tool_call_start = response_text.find("<tool_call>").unwrap();
    let first_split = tool_call_start + "<tool_".len();
    let second_split = first_split + "call>{\"name\":\"Shell\"".len();
    let frames = [
        json!({"type":"response.output_text.delta","delta":&response_text[..first_split]}),
        json!({"type":"response.output_text.delta","delta":&response_text[first_split..second_split]}),
        json!({"type":"response.output_text.delta","delta":&response_text[second_split..]}),
        json!({"type":"response.output_text.done","text":response_text}),
        json!({"type":"response.completed"}),
    ];

    let events = replay("deepseek-v4.1-flash", &frames).await;

    assert_eq!(visible_text(&events), "我先检查项目目录。\n");
    let calls = events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::ToolCallStart {
                index,
                call_id,
                name,
            } => Some((*index, call_id.clone(), name.clone())),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, 0);
    assert_eq!(calls[0].2, "Shell");
    assert!(!calls[0].1.is_empty());
    assert!(events.contains(&ModelEvent::ToolCallArgumentsDelta {
        index: 0,
        delta: arguments.to_string(),
    }));
    assert!(events.contains(&ModelEvent::ToolCallEnd { index: 0 }));
    assert_eq!(
        events.last(),
        Some(&ModelEvent::Done(FinishReason::ToolUse))
    );
}

fn batched_calls(calls: &[String]) -> String {
    format!(
        "{}\n</｜｜DSML｜｜ calls>",
        calls
            .iter()
            .map(|call| format!("<tool_call>{call}</call>"))
            .collect::<Vec<_>>()
            .join("\n<call>\n")
    )
}

#[tokio::test]
async fn deepseek_recovers_all_sixteen_batched_reads_in_the_next_round() {
    let model = "deepseek-v4.1-flash";
    let previous = replay(model, &[
        json!({"type":"response.output_text.done","text":r#"<tool_call>{"name":"Read","arguments":{"path":"go.mod"}}</｜｜DSML｜｜ parameter></｜｜DSML｜｜ invoke></｜｜DSML｜｜ calls>"#}),
        json!({"type":"response.completed"}),
    ]).await;
    let mut ids = std::collections::BTreeSet::new();
    for event in previous {
        if let ModelEvent::ToolCallStart { call_id, .. } = event {
            ids.insert(call_id);
        }
    }
    assert_eq!(ids.len(), 1);

    let arguments: Vec<_> = (0..16)
        .map(|i| json!({"path":format!(r"E:\project\internal\file{i}.go")}))
        .collect();
    let calls: Vec<_> = arguments
        .iter()
        .map(|args| json!({"name":"Read","arguments":args}).to_string())
        .collect();
    let batch = batched_calls(&calls);
    let mut frames: Vec<_> = batch
        .chars()
        .map(|ch| json!({"type":"response.output_text.delta","delta":ch.to_string()}))
        .collect();
    frames.extend([
        json!({"type":"response.output_text.done","text":batch}),
        json!({"type":"response.output_item.done","output_index":0,"item":{
            "type":"message","content":[{"type":"output_text","text":batch}]
        }}),
        json!({"type":"response.completed"}),
    ]);
    let events = replay(model, &frames).await;

    assert_eq!(visible_text(&events), "");
    let mut stream = events.iter().skip(1);
    for (index, args) in arguments.iter().enumerate() {
        let Some(ModelEvent::ToolCallStart {
            index: actual,
            call_id,
            name,
        }) = stream.next()
        else {
            panic!("missing tool call {index}");
        };
        assert_eq!(*actual, index);
        assert_eq!(name, "Read");
        assert!(ids.insert(call_id.clone()), "reused tool call ID {call_id}");
        assert_eq!(
            stream.next(),
            Some(&ModelEvent::ToolCallArgumentsDelta {
                index,
                delta: args.to_string()
            })
        );
        assert_eq!(stream.next(), Some(&ModelEvent::ToolCallEnd { index }));
    }
    assert_eq!(
        stream.next(),
        Some(&ModelEvent::Done(FinishReason::ToolUse))
    );
    assert!(stream.next().is_none());
}

#[tokio::test]
async fn deepseek_batched_reads_keep_native_calls_and_surrounding_text() {
    let params = json!({"path":"router.go"});
    let batch = batched_calls(&[
        json!({"name":"Read","arguments":params}).to_string(),
        json!({"name":"Read","arguments":{"path":"service.go"}}).to_string(),
    ]);
    let frames = [
        json!({"type":"response.output_text.delta","delta":format!("保留 <tool_call> 这个例子。\n<｜｜DSML｜｜ calls>\n<call>\n{batch}\n读完再汇总。")}),
        json!({"type":"response.output_item.done","output_index":2,"item":{
            "type":"function_call","call_id":"native","name":"Read","arguments":params.to_string()
        }}),
    ];
    let events = replay("deepseek-v4.1-flash", &frames).await;
    assert_eq!(
        visible_text(&events),
        "保留 <tool_call> 这个例子。\n\n读完再汇总。"
    );
    let starts: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ModelEvent::ToolCallStart { index, call_id, .. } => Some((*index, call_id.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[0], (2, "native"));
    assert_eq!(starts[1].0, 3);
    assert!(events.contains(&ModelEvent::ToolCallArgumentsDelta {
        index: 3,
        delta: json!({"path":"service.go"}).to_string()
    }));
    assert_eq!(
        events.last(),
        Some(&ModelEvent::Done(FinishReason::ToolUse))
    );
}

#[tokio::test]
async fn deepseek_preserves_unconfirmed_or_invalid_batches_as_text() {
    let read = json!({"name":"Read","arguments":{"path":"file.go"}}).to_string();
    let complete = batched_calls(&[read.clone(), read.clone()]);
    let truncated = complete
        .strip_suffix("</｜｜DSML｜｜ calls>")
        .unwrap()
        .to_owned();
    let unknown = json!({"name":"Unknown","arguments":{}}).to_string();
    for (model, text, ending) in [
        ("deepseek-v4.1-flash", truncated, "response.incomplete"),
        (
            "deepseek-v4.1-flash",
            batched_calls(&[read.clone(), unknown, read.clone()]),
            "response.completed",
        ),
        (
            "deepseek-v4.1-flash",
            batched_calls(&[read.clone(), "{bad json}".into(), read]),
            "response.completed",
        ),
        ("gpt-test", complete, "response.completed"),
    ] {
        let events = replay(
            model,
            &[
                json!({"type":"response.output_text.done","text":text}),
                json!({"type":ending}),
            ],
        )
        .await;
        assert_eq!(visible_text(&events), text);
        assert!(!events
            .iter()
            .any(|e| matches!(e, ModelEvent::ToolCallStart { .. })));
    }
}
