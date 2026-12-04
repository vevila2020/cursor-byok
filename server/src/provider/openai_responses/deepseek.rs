//! Reconcile text-encoded tool calls from some DeepSeek Responses endpoints.
use super::ResponseToolState;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const TOOL_CALL: &str = "<tool_call>";
const CALL: &str = "<call>";
const END_CALL: &str = "</call>";
const DSML_OPEN: &str = "<｜｜DSML｜｜";
const DSML_CLOSE: &str = "</｜｜DSML｜｜";
const TAG_PREFIXES: [&str; 4] = [TOOL_CALL, CALL, DSML_OPEN, DSML_CLOSE];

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

struct JsonCall {
    name: String,
    arguments: Value,
}

enum ToolMarkup {
    DsmlCalls(Vec<JsonCall>),
    Echo(JsonCall),
    Literal,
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
            if let Some((markup, after)) = parse_tool_markup(tail) {
                let literal = &tail[..tail.len() - after.len()];
                match markup {
                    ToolMarkup::DsmlCalls(mut calls) => {
                        calls.retain(|call| !matches_native_tool(call, tools));
                        if calls
                            .iter()
                            .all(|call| self.allowed_tools.contains(&call.name))
                        {
                            output.extend(calls.into_iter().map(|call| ToolEchoPart::ToolCall {
                                name: call.name,
                                arguments: call.arguments.to_string(),
                            }));
                        } else {
                            push_text(&mut output, literal);
                        }
                    }
                    ToolMarkup::Echo(call) if matches_native_tool(&call, tools) => {}
                    _ => push_text(&mut output, literal),
                }
                rest = after;
                continue;
            }
            if matches!(marker, DSML_OPEN | DSML_CLOSE) && !tools.is_empty() {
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

fn parse_tool_markup(input: &str) -> Option<(ToolMarkup, &str)> {
    let input = dsml_tag(input, DSML_OPEN, "calls")
        .unwrap_or(input)
        .trim_start();
    let json = input
        .strip_prefix(CALL)
        .unwrap_or(input)
        .trim_start()
        .strip_prefix(TOOL_CALL)?;
    if let Some((call, after_json)) = parse_json_tool_call(json) {
        if let Some(after) = after_dsml_tool_call(after_json) {
            return Some((ToolMarkup::DsmlCalls(vec![call]), after));
        }
        if let Some(after) = after_tool_call(after_json) {
            return Some((ToolMarkup::Echo(call), after));
        }
        let after = after_json.trim_start().strip_prefix(END_CALL)?;
        return Some(parse_call_batch(Some(call), after));
    }
    let (invalid, after) = json.split_once(END_CALL)?;
    // A literal mention of <tool_call> can precede a separate, valid batch.
    (!invalid.contains(TOOL_CALL)).then(|| parse_call_batch(None, after))
}

// The first <call> can be absent. Each entry ends with </call>, and only a
// final DSML calls tag confirms the batch. An invalid batch stays literal.
fn parse_call_batch(first: Option<JsonCall>, mut rest: &str) -> (ToolMarkup, &str) {
    let mut calls = vec![first];
    while let Some(entry) = rest.trim_start().strip_prefix(CALL) {
        let (call, suffix) = match entry
            .trim_start()
            .strip_prefix(TOOL_CALL)
            .and_then(parse_json_tool_call)
        {
            Some((call, suffix)) => (Some(call), suffix),
            None => (None, entry),
        };
        let Some((extra, after)) = suffix.split_once(END_CALL) else {
            return (ToolMarkup::Literal, "");
        };
        calls.push(call.filter(|_| extra.trim().is_empty()));
        rest = after;
    }
    let Some(after) = dsml_tag(rest, DSML_CLOSE, "calls") else {
        return (ToolMarkup::Literal, rest);
    };
    let calls = calls.into_iter().collect::<Option<Vec<_>>>();
    (
        calls.map_or(ToolMarkup::Literal, ToolMarkup::DsmlCalls),
        after,
    )
}

fn parse_json_tool_call(input: &str) -> Option<(JsonCall, &str)> {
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
    Some((
        JsonCall { name, arguments },
        &input[decoder.byte_offset()..],
    ))
}

fn matches_native_tool(call: &JsonCall, tools: &BTreeMap<usize, ResponseToolState>) -> bool {
    tools.values().any(|tool| {
        tool.name.as_deref() == Some(call.name.as_str())
            && serde_json::from_str::<Value>(&tool.arguments)
                .is_ok_and(|args| args == call.arguments)
    })
}

fn after_tool_call(input: &str) -> Option<&str> {
    input.trim_start().strip_prefix("</tool_call>")
}

fn after_dsml_tool_call(input: &str) -> Option<&str> {
    let input = after_tool_call(input).unwrap_or(input);
    let input = dsml_tag(input, DSML_CLOSE, "parameter")?;
    let input = dsml_tag(input, DSML_CLOSE, "invoke")?;
    dsml_tag(input, DSML_CLOSE, "calls")
}

fn dsml_tag<'a>(input: &'a str, prefix: &str, name: &str) -> Option<&'a str> {
    let (header, rest) = input.trim_start().strip_prefix(prefix)?.split_once('>')?;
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
    rest.match_indices(DSML_CLOSE).find_map(|(offset, _)| {
        let (tag, after) = rest[offset + DSML_CLOSE.len()..].split_once('>')?;
        (tag.trim() == name).then_some(after)
    })
}
