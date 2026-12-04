//! Reconcile Responses text deltas and snapshots before publishing visible text.
use super::{
    deepseek::{ToolEcho, ToolEchoPart},
    update_response_tool, ModelEvent, ResponseToolArguments, ResponseToolState,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct ResponseText {
    open: bool,
    // Keep raw text for snapshot reconciliation, including bytes held out of the UI.
    streamed: BTreeMap<(u64, u64), String>,
    tool_echo: Option<ToolEcho>,
}

pub(super) fn text_index(frame: &Value) -> (u64, u64) {
    (
        frame["output_index"].as_u64().unwrap_or_default(),
        frame["content_index"].as_u64().unwrap_or_default(),
    )
}

impl ResponseText {
    pub(super) fn new(request: &Value) -> Self {
        let is_deepseek = request["model"].as_str().is_some_and(|model| {
            model
                .rsplit('/')
                .next()
                .is_some_and(|id| id.to_ascii_lowercase().starts_with("deepseek"))
        });
        let has_tools = request["tools"]
            .as_array()
            .is_some_and(|tools| !tools.is_empty());
        let allowed_tools = request["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect::<BTreeSet<_>>();
        Self {
            tool_echo: (is_deepseek && has_tools).then(|| ToolEcho::new(allowed_tools)),
            ..Self::default()
        }
    }

    pub(super) fn delta(&mut self, index: (u64, u64), delta: &str) -> Vec<ModelEvent> {
        self.streamed.entry(index).or_default().push_str(delta);
        match &mut self.tool_echo {
            Some(echo) => {
                let visible = echo.push(delta);
                if visible.is_empty() && !delta.is_empty() {
                    return Vec::new();
                }
                self.emit(visible)
            }
            None => self.emit(delta.to_owned()),
        }
    }

    pub(super) fn snapshot(&mut self, index: (u64, u64), final_text: &str) -> Vec<ModelEvent> {
        let streamed = self.streamed.get(&index).map_or("", String::as_str);
        match final_text.strip_prefix(streamed) {
            Some(suffix) if !suffix.is_empty() => self.delta(index, suffix),
            _ => Vec::new(),
        }
    }

    pub(super) fn item_snapshot(&mut self, frame: &Value, item: &Value) -> Vec<ModelEvent> {
        let Some(parts) = item["content"].as_array() else {
            return Vec::new();
        };
        let (output_index, _) = text_index(frame);
        let mut events = Vec::new();
        for (index, part) in parts
            .iter()
            .enumerate()
            .filter(|(_, part)| part["type"] == "output_text")
        {
            if let Some(final_text) = part["text"].as_str() {
                events.extend(self.snapshot((output_index, index as u64), final_text));
            }
        }
        events
    }

    fn emit(&mut self, visible: String) -> Vec<ModelEvent> {
        let mut events = Vec::new();
        if !self.open {
            self.open = true;
            events.push(ModelEvent::TextStart);
        }
        events.push(ModelEvent::TextDelta(visible));
        events
    }

    pub(super) fn end(&mut self) -> Option<ModelEvent> {
        std::mem::take(&mut self.open).then_some(ModelEvent::TextEnd)
    }

    pub(super) fn finish(
        &mut self,
        tools: &mut BTreeMap<usize, ResponseToolState>,
    ) -> crate::Result<(Vec<ModelEvent>, bool)> {
        let mut events = Vec::new();
        let mut synthesized_tool = false;
        if let Some(echo) = self.tool_echo.take() {
            let mut next_tool_index = tools
                .keys()
                .next_back()
                .map_or(0, |index| index.saturating_add(1));
            for part in echo.finish(tools) {
                match part {
                    ToolEchoPart::Text(visible) => {
                        if !visible.is_empty() {
                            events.extend(self.emit(visible));
                        }
                    }
                    ToolEchoPart::ToolCall { name, arguments } => {
                        if let Some(end) = self.end() {
                            events.push(end);
                        }
                        let call_id = format!("deepseek-text-{}", uuid::Uuid::new_v4());
                        let item = serde_json::json!({"call_id":call_id, "name":name});
                        events.extend(update_response_tool(
                            next_tool_index,
                            &item,
                            ResponseToolArguments::Snapshot(&arguments),
                            true,
                            tools,
                        )?);
                        next_tool_index = next_tool_index.saturating_add(1);
                        synthesized_tool = true;
                    }
                }
            }
        }
        events.extend(self.end());
        Ok((events, synthesized_tool))
    }
}
