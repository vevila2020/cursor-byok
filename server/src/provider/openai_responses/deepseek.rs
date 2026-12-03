//! Remove text copies of native tool calls emitted by some DeepSeek Responses endpoints.
use super::ResponseToolState;
use serde_json::Value;
use std::collections::BTreeMap;

const TOOL_CALL: &str = "<tool_call>";
const DSML: &str = "｜｜DSML｜｜";
const TAG_PREFIXES: [&str; 3] = [TOOL_CALL, "<｜｜DSML｜｜", "</｜｜DSML｜｜"];

#[derive(Default)]
pub(super) struct ToolEcho {
    // An echo can span text items, with reasoning and native tool events in between.
    pending: String,
    confirmed_prefix: bool,
}

impl ToolEcho {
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

    pub(super) fn finish(self, tools: &BTreeMap<usize, ResponseToolState>) -> String {
        let pending = self.pending;
        if !self.confirmed_prefix || !tools.values().any(|tool| tool.started) {
            return pending;
        }
        let mut output = String::new();
        let mut rest = pending.as_str();
        while let Some((offset, marker)) = next_marker(rest) {
            let tail = &rest[offset..];
            output.push_str(&rest[..offset]);
            if marker == TOOL_CALL {
                if let Some(after) = after_json_echo(&tail[TOOL_CALL.len()..], tools) {
                    rest = after;
                    continue;
                }
            } else if let Some(after) = after_dsml(tail, marker) {
                rest = after;
                continue;
            }
            output.push_str(marker);
            rest = &tail[marker.len()..];
        }
        output.push_str(rest);
        if output.trim().is_empty() && output.len() != pending.len() {
            output.clear();
        }
        output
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

fn after_json_echo<'a>(
    input: &'a str,
    tools: &BTreeMap<usize, ResponseToolState>,
) -> Option<&'a str> {
    let mut decoder = serde_json::Deserializer::from_str(input).into_iter::<Value>();
    let object = decoder.next()?.ok()?;
    let name = object.get("name")?.as_str()?;
    let arguments = object.get("arguments")?;
    let matched = tools.values().any(|tool| {
        tool.name.as_deref() == Some(name)
            && serde_json::from_str::<Value>(&tool.arguments).is_ok_and(|args| &args == arguments)
    });
    let rest = &input[decoder.byte_offset()..];
    matched.then(|| {
        rest.trim_start()
            .strip_prefix("</tool_call>")
            .unwrap_or(rest)
    })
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
