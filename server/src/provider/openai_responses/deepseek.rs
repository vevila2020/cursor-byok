//! Reconcile text-encoded tool calls from some DeepSeek Responses endpoints.
use super::ResponseToolState;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const TOOL_CALL: &str = "<tool_call>";
const DSML: &str = "｜｜DSML｜｜";
const TAG_PREFIXES: [&str; 3] = [TOOL_CALL, "<｜｜DSML｜｜", "</｜｜DSML｜｜"];

#[derive(Default)]
pub(super) struct ToolEcho {
    // An echo can span text items, with reasoning and native tool events in between.
    pending: String,
    confirmed_prefix: bool,
    allowed_tools: BTreeSet<String>,
}

pub(super) enum ToolEchoPart {
    Text(String),
    ToolCall { name: String, arguments: String },
}

impl ToolEcho {
    pub(super) fn new(allowed_tools: BTreeSet<String>) -> Self {
        Self {
            allowed_tools,
            ..Self::default()
        }
    }

    pub(super) fn push(&mut self, delta: &str) -> String {
        if self.confirmed_prefix {
            self.pending.push_str(delta);
            return String::new();
        }
        let mut text = std::mem::take(&mut self.pending);
        text.push_str(delta);
        for (offset, _) in text.match_indices('<') {
            let tail = &text[offset..];
            self.confirmed_prefix = TAG_PREFIXES.iter().any(|tag| tail.starts_with(tag));
            if self.confirmed_prefix || TAG_PREFIXES.iter().any(|tag| tag.starts_with(tail)) {
                self.pending = text.split_off(offset);
                break;
            }
        }
        text
    }

    pub(super) fn finish(self, tools: &BTreeMap<usize, ResponseToolState>) -> Vec<ToolEchoPart> {
        let pending = self.pending;
        if !self.confirmed_prefix {
            return vec![ToolEchoPart::Text(pending)];
        }
        let mut output = Vec::new();
        let mut rest = pending.as_str();
        while let Some((offset, marker)) = next_marker(rest) {
            let tail = &rest[offset..];
            push_text(&mut output, &rest[..offset]);
            if marker == TOOL_CALL {
                if let Some((name, arguments, after_json)) =
                    parse_json_tool_call(&tail[TOOL_CALL.len()..])
                {
                    let matches_native = matches_native_tool(&name, &arguments, tools);
                    if let Some(after) = after_dsml_tool_call(after_json) {
                        if matches_native {
                            rest = after;
                            continue;
                        }
                        if self.allowed_tools.contains(&name) {
                            output.push(ToolEchoPart::ToolCall {
                                name,
                                arguments: arguments.to_string(),
                            });
                            rest = after;
                            continue;
                        }
                    }
                    if matches_native {
                        if let Some(after) = after_tool_call(after_json) {
                            rest = after;
                            continue;
                        }
                    }
                }
            } else if !tools.is_empty() {
                if let Some(after) = after_dsml(tail, marker) {
                    rest = after;
                    continue;
                }
            }
            push_text(&mut output, marker);
            rest = &tail[marker.len()..];
        }
        push_text(&mut output, rest);
        if !output.is_empty()
            && output.iter().all(|part| match part {
                ToolEchoPart::Text(text) => text.trim().is_empty(),
                ToolEchoPart::ToolCall { .. } => true,
            })
        {
            output
                .retain(|part| !matches!(part, ToolEchoPart::Text(text) if text.trim().is_empty()));
        }
        output
    }
}

fn push_text(output: &mut Vec<ToolEchoPart>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(ToolEchoPart::Text(previous)) = output.last_mut() {
        previous.push_str(text);
    } else {
        output.push(ToolEchoPart::Text(text.to_owned()));
    }
}

fn next_marker(input: &str) -> Option<(usize, &'static str)> {
    input.match_indices('<').find_map(|(offset, _)| {
        TAG_PREFIXES
            .iter()
            .find(|tag| input[offset..].starts_with(**tag))
            .map(|tag| (offset, *tag))
    })
}

fn parse_json_tool_call(input: &str) -> Option<(String, Value, &str)> {
    let mut decoder = serde_json::Deserializer::from_str(input).into_iter::<Value>();
    let object = decoder.next()?.ok()?;
    let name = object.get("name")?.as_str()?.to_owned();
    let arguments = object.get("arguments")?;
    let arguments = match arguments {
        Value::Object(_) => arguments.clone(),
        Value::String(encoded) => serde_json::from_str(encoded).ok()?,
        _ => return None,
    };
    arguments.as_object()?;
    Some((name, arguments, &input[decoder.byte_offset()..]))
}

fn matches_native_tool(
    name: &str,
    arguments: &Value,
    tools: &BTreeMap<usize, ResponseToolState>,
) -> bool {
    tools.values().any(|tool| {
        tool.name.as_deref() == Some(name)
            && serde_json::from_str::<Value>(&tool.arguments).is_ok_and(|args| &args == arguments)
    })
}

fn after_tool_call(input: &str) -> Option<&str> {
    input.trim_start().strip_prefix("</tool_call>")
}

fn after_dsml_tool_call(input: &str) -> Option<&str> {
    let input = after_tool_call(input).unwrap_or(input);
    let input = consume_dsml_closing(input, "parameter")?;
    let input = consume_dsml_closing(input, "invoke")?;
    consume_dsml_closing(input, "calls")
}

fn consume_dsml_closing<'a>(input: &'a str, name: &str) -> Option<&'a str> {
    let input = input.trim_start();
    let tail = input.strip_prefix(&format!("</{DSML}"))?;
    let (header, rest) = tail.split_once('>')?;
    (header.trim() == name).then_some(rest)
}

fn after_dsml<'a>(input: &'a str, marker: &str) -> Option<&'a str> {
    let (header, rest) = input[marker.len()..].split_once('>')?;
    let name = header.split_whitespace().next()?;
    if !matches!(name, "calls" | "tool_calls" | "invoke" | "parameter") {
        return None;
    }
    if marker.starts_with("</") {
        return (header.trim() == name).then_some(rest);
    }
    let closing_prefix = format!("</{DSML}");
    rest.match_indices(&closing_prefix).find_map(|(offset, _)| {
        let (tag, after) = rest[offset + closing_prefix.len()..].split_once('>')?;
        (tag.trim() == name).then_some(after)
    })
}
