//! Reconcile Responses text deltas and snapshots before publishing visible text.
use super::{deepseek::ToolEcho, ModelEvent, ResponseToolState};
use serde_json::Value;
use std::collections::BTreeMap;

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
        Self {
            tool_echo: (is_deepseek && has_tools).then(ToolEcho::default),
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

    pub(super) fn finish(&mut self, tools: &BTreeMap<usize, ResponseToolState>) -> Vec<ModelEvent> {
        let mut events = Vec::new();
        if let Some(echo) = self.tool_echo.take() {
            let visible = echo.finish(tools);
            if !visible.is_empty() {
                events = self.emit(visible);
            }
        }
        events.extend(self.end());
        events
    }
}
