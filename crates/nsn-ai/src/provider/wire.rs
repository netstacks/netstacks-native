//! The three wire formats: the request body each one wants and the decoder that
//! turns its frames into [`ProviderEvent`]s.
//!
//! Decoders read fields through `serde_json::Value` pointers: only the fields
//! used are named, so a provider adding fields changes nothing.

use serde_json::{Value, json};

use super::config::ProviderKind;
use super::error::ProviderError;
use super::framing::Frame;
use super::{
    Options, PROPOSE_COMMAND_TOOL, ProviderEvent, RawProposal, Role, SanitizedRequest, Usage,
};

/// Default reply budget where the provider requires one.
const DEFAULT_MAX_TOKENS: u32 = 4096;

/// Which wire format a provider kind speaks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Wire {
    Anthropic,
    OpenAi,
    Ollama,
}

impl Wire {
    pub(crate) const fn of(kind: ProviderKind) -> Self {
        match kind {
            ProviderKind::Anthropic => Self::Anthropic,
            ProviderKind::Ollama => Self::Ollama,
            ProviderKind::OpenAi
            | ProviderKind::OpenRouter
            | ProviderKind::LiteLlm
            | ProviderKind::Custom => Self::OpenAi,
        }
    }

    /// The path of the chat call, relative to the base URL.
    pub(crate) const fn chat_path(self) -> &'static str {
        match self {
            Self::Anthropic => "/v1/messages",
            Self::OpenAi => "/chat/completions",
            Self::Ollama => "/api/chat",
        }
    }

    /// The path of the model-list call.
    pub(crate) const fn models_path(self) -> &'static str {
        match self {
            Self::Anthropic => "/v1/models?limit=1000",
            Self::OpenAi => "/models",
            Self::Ollama => "/api/tags",
        }
    }
}

fn tool_description() -> &'static str {
    "Propose one command for the user to review. NetStacks never runs it: the user decides whether to type it at the terminal."
}

fn tool_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "command": {"type": "string", "description": "The single command line."},
            "rationale": {"type": "string", "description": "Why this command, in one sentence."}
        },
        "required": ["command"]
    })
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::User => "user",
        Role::Assistant => "assistant",
    }
}

/// The JSON body of a streaming chat call.
pub(crate) fn request_body(
    kind: ProviderKind,
    request: &SanitizedRequest,
    options: &Options,
) -> Value {
    let messages = |system_in_list: bool| -> Vec<Value> {
        let mut list = Vec::new();
        if let (true, Some(system)) = (system_in_list, request.system()) {
            list.push(json!({"role": "system", "content": system}));
        }
        for message in request.messages() {
            list.push(json!({"role": role_name(message.role()), "content": message.text()}));
        }
        list
    };
    match Wire::of(kind) {
        Wire::Anthropic => {
            let mut body = json!({
                "model": options.model,
                "max_tokens": options.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
                "stream": true,
                "messages": messages(false),
            });
            if let Some(system) = request.system() {
                body["system"] = json!(system);
            }
            if let Some(temperature) = options.temperature {
                body["temperature"] = json!(temperature);
            }
            if options.propose_command {
                body["tools"] = json!([{
                    "name": PROPOSE_COMMAND_TOOL,
                    "description": tool_description(),
                    "input_schema": tool_schema(),
                }]);
            }
            body
        }
        Wire::OpenAi => {
            let mut body = json!({
                "model": options.model,
                "stream": true,
                "stream_options": {"include_usage": true},
                "messages": messages(true),
            });
            if let Some(max) = options.max_tokens {
                let key = if kind == ProviderKind::OpenAi {
                    "max_completion_tokens"
                } else {
                    "max_tokens"
                };
                body[key] = json!(max);
            }
            if let Some(temperature) = options.temperature {
                body["temperature"] = json!(temperature);
            }
            if options.propose_command {
                body["tools"] = function_tool();
            }
            body
        }
        Wire::Ollama => {
            let mut settings = serde_json::Map::new();
            if let Some(max) = options.max_tokens {
                settings.insert("num_predict".into(), json!(max));
            }
            if let Some(temperature) = options.temperature {
                settings.insert("temperature".into(), json!(temperature));
            }
            let mut body = json!({
                "model": options.model,
                "stream": true,
                "messages": messages(true),
                "options": settings,
            });
            if options.propose_command {
                body["tools"] = function_tool();
            }
            body
        }
    }
}

fn function_tool() -> Value {
    json!([{
        "type": "function",
        "function": {
            "name": PROPOSE_COMMAND_TOOL,
            "description": tool_description(),
            "parameters": tool_schema(),
        }
    }])
}

/// Turns a finished tool call into an event. A call to any other tool is
/// ignored (nothing else is ever offered); a call to ours whose arguments do
/// not parse is shown as text, never acted on.
fn tool_call_event(name: &str, arguments: &str) -> Option<ProviderEvent> {
    if name != PROPOSE_COMMAND_TOOL {
        return None;
    }
    let parsed: Option<Value> = serde_json::from_str(arguments).ok();
    let command = parsed
        .as_ref()
        .and_then(|v| v.get("command"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|c| !c.is_empty());
    match command {
        Some(command) => Some(ProviderEvent::Proposal(RawProposal {
            command: command.to_owned(),
            rationale: parsed
                .as_ref()
                .and_then(|v| v.get("rationale"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned(),
        })),
        None if arguments.trim().is_empty() => None,
        None => Some(ProviderEvent::Text(arguments.to_owned())),
    }
}

fn parse(data: &str) -> Result<Value, ProviderError> {
    serde_json::from_str(data).map_err(|_| ProviderError::malformed("a frame was not JSON"))
}

fn count(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64)
}

fn error_message(value: &Value) -> String {
    value
        .pointer("/error/message")
        .or_else(|| value.get("error"))
        .or_else(|| value.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("the provider reported an error")
        .to_owned()
}

/// What a decoder produces from the frames of one reply.
pub(crate) trait Decoder: Send {
    /// Decode one frame.
    fn frame(&mut self, frame: &Frame) -> Result<Vec<ProviderEvent>, ProviderError>;

    /// The stream ended without the terminator. Most formats call that an
    /// error; a decoder may finish the reply when it has seen enough.
    fn end_without_terminator(&mut self) -> Result<Vec<ProviderEvent>, ProviderError> {
        Err(ProviderError::malformed(
            "the stream ended before the reply was complete",
        ))
    }
}

pub(crate) fn decoder(wire: Wire) -> Box<dyn Decoder> {
    match wire {
        Wire::Anthropic => Box::<AnthropicDecoder>::default(),
        Wire::OpenAi => Box::<OpenAiDecoder>::default(),
        Wire::Ollama => Box::<OllamaDecoder>::default(),
    }
}

#[derive(Default)]
struct AnthropicDecoder {
    input: u64,
    output: u64,
    saw_usage: bool,
    /// Open tool blocks: (index, tool name, argument JSON so far).
    tools: Vec<(u64, String, String)>,
}

impl Decoder for AnthropicDecoder {
    fn frame(&mut self, frame: &Frame) -> Result<Vec<ProviderEvent>, ProviderError> {
        let value = parse(&frame.data)?;
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let index = count(value.get("index")).unwrap_or(0);
        let mut out = Vec::new();
        match kind {
            "message_start" => {
                if let Some(n) = count(value.pointer("/message/usage/input_tokens")) {
                    self.input = n;
                    self.saw_usage = true;
                }
                if let Some(n) = count(value.pointer("/message/usage/output_tokens")) {
                    self.output = n;
                }
            }
            "content_block_start" => {
                let block = value.get("content_block");
                if block.and_then(|b| b.get("type")).and_then(Value::as_str) == Some("tool_use") {
                    let name = block
                        .and_then(|b| b.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    self.tools.push((index, name.to_owned(), String::new()));
                }
            }
            "content_block_delta" => {
                let delta = value.get("delta");
                let field = |name: &str| delta.and_then(|d| d.get(name)).and_then(Value::as_str);
                match delta.and_then(|d| d.get("type")).and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(text) = field("text") {
                            out.push(ProviderEvent::Text(text.to_owned()));
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(text) = field("thinking") {
                            out.push(ProviderEvent::Reasoning(text.to_owned()));
                        }
                    }
                    Some("input_json_delta") => {
                        if let (Some(part), Some(tool)) = (
                            field("partial_json"),
                            self.tools.iter_mut().find(|(i, ..)| *i == index),
                        ) {
                            tool.2.push_str(part);
                        }
                    }
                    _ => {}
                }
            }
            "content_block_stop" => {
                if let Some(position) = self.tools.iter().position(|(i, ..)| *i == index) {
                    let (_, name, arguments) = self.tools.remove(position);
                    out.extend(tool_call_event(&name, &arguments));
                }
            }
            "message_delta" => {
                if let Some(n) = count(value.pointer("/usage/output_tokens")) {
                    self.output = n;
                    self.saw_usage = true;
                }
                if let Some(n) = count(value.pointer("/usage/input_tokens")) {
                    self.input = n;
                }
            }
            "message_stop" => {
                if self.saw_usage {
                    out.push(ProviderEvent::Usage(Usage {
                        input: self.input,
                        output: self.output,
                        estimated: false,
                    }));
                }
                out.push(ProviderEvent::Done);
            }
            "error" => return Err(stream_error(&value)),
            _ => {}
        }
        Ok(out)
    }
}

fn stream_error(value: &Value) -> ProviderError {
    let message = error_message(value);
    let kind = value
        .pointer("/error/type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match kind {
        "authentication_error" | "permission_error" => ProviderError::Auth { status: 0, message },
        "rate_limit_error" => ProviderError::RateLimited {
            retry_after: None,
            message,
        },
        "invalid_request_error" | "not_found_error" | "request_too_large" => {
            ProviderError::Rejected { status: 0, message }
        }
        _ => ProviderError::Unavailable { status: 0, message },
    }
}

#[derive(Default)]
struct OpenAiDecoder {
    usage: Option<Usage>,
    finished: bool,
    /// Tool calls by index: (name, arguments so far).
    tools: Vec<(u64, String, String)>,
}

impl OpenAiDecoder {
    fn flush_tools(&mut self, out: &mut Vec<ProviderEvent>) {
        for (_, name, arguments) in std::mem::take(&mut self.tools) {
            out.extend(tool_call_event(&name, &arguments));
        }
    }

    fn close(&mut self, out: &mut Vec<ProviderEvent>) {
        self.flush_tools(out);
        out.extend(self.usage.take().map(ProviderEvent::Usage));
        out.push(ProviderEvent::Done);
    }
}

impl Decoder for OpenAiDecoder {
    fn frame(&mut self, frame: &Frame) -> Result<Vec<ProviderEvent>, ProviderError> {
        let mut out = Vec::new();
        if frame.data.trim() == "[DONE]" {
            self.close(&mut out);
            return Ok(out);
        }
        let value = parse(&frame.data)?;
        if value.get("error").is_some_and(|e| !e.is_null()) {
            return Err(ProviderError::Unavailable {
                status: 0,
                message: error_message(&value),
            });
        }
        if let Some(usage) = value.get("usage").filter(|u| u.is_object())
            && let (Some(input), Some(output)) = (
                count(usage.get("prompt_tokens")),
                count(usage.get("completion_tokens")),
            )
        {
            self.usage = Some(Usage {
                input,
                output,
                estimated: false,
            });
        }
        let Some(choice) = value.pointer("/choices/0") else {
            return Ok(out);
        };
        let delta = choice.get("delta");
        let text = |name: &str| {
            delta
                .and_then(|d| d.get(name))
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
        };
        if let Some(reasoning) = text("reasoning_content").or_else(|| text("reasoning")) {
            out.push(ProviderEvent::Reasoning(reasoning.to_owned()));
        }
        if let Some(content) = text("content") {
            out.push(ProviderEvent::Text(content.to_owned()));
        }
        for call in delta
            .and_then(|d| d.get("tool_calls"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let index = count(call.get("index")).unwrap_or(0);
            let slot = if let Some(slot) = self.tools.iter().position(|(i, ..)| *i == index) {
                slot
            } else {
                self.tools.push((index, String::new(), String::new()));
                self.tools.len() - 1
            };
            if let Some(name) = call.pointer("/function/name").and_then(Value::as_str) {
                self.tools[slot].1.push_str(name);
            }
            if let Some(part) = call.pointer("/function/arguments").and_then(Value::as_str) {
                self.tools[slot].2.push_str(part);
            }
        }
        if choice.get("finish_reason").is_some_and(|r| !r.is_null()) {
            self.finished = true;
            self.flush_tools(&mut out);
        }
        Ok(out)
    }

    fn end_without_terminator(&mut self) -> Result<Vec<ProviderEvent>, ProviderError> {
        if !self.finished {
            return Err(ProviderError::malformed(
                "the stream ended before the reply was complete",
            ));
        }
        let mut out = Vec::new();
        self.close(&mut out);
        Ok(out)
    }
}

#[derive(Default)]
struct OllamaDecoder;

impl Decoder for OllamaDecoder {
    fn frame(&mut self, frame: &Frame) -> Result<Vec<ProviderEvent>, ProviderError> {
        let value = parse(&frame.data)?;
        if let Some(message) = value.get("error").and_then(Value::as_str) {
            return Err(ProviderError::Unavailable {
                status: 0,
                message: message.to_owned(),
            });
        }
        let mut out = Vec::new();
        let message = value.get("message");
        let text = |name: &str| {
            message
                .and_then(|m| m.get(name))
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
        };
        if let Some(thinking) = text("thinking") {
            out.push(ProviderEvent::Reasoning(thinking.to_owned()));
        }
        if let Some(content) = text("content") {
            out.push(ProviderEvent::Text(content.to_owned()));
        }
        for call in message
            .and_then(|m| m.get("tool_calls"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let name = call
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = match call.pointer("/function/arguments") {
                Some(Value::String(text)) => text.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            out.extend(tool_call_event(name, &arguments));
        }
        if value.get("done").and_then(Value::as_bool) == Some(true) {
            if let (Some(input), Some(output)) = (
                count(value.get("prompt_eval_count")),
                count(value.get("eval_count")),
            ) {
                out.push(ProviderEvent::Usage(Usage {
                    input,
                    output,
                    estimated: false,
                }));
            }
            out.push(ProviderEvent::Done);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(data: &str) -> Frame {
        Frame {
            event: None,
            data: data.to_owned(),
        }
    }

    fn run(wire: Wire, frames: &[&str]) -> Vec<ProviderEvent> {
        let mut decoder = decoder(wire);
        frames
            .iter()
            .flat_map(|f| decoder.frame(&frame(f)).expect("frame"))
            .collect()
    }

    #[test]
    fn a_bad_tool_argument_is_text_and_an_unknown_tool_is_ignored() {
        assert_eq!(
            tool_call_event(PROPOSE_COMMAND_TOOL, "{\"command\": \"show ver"),
            Some(ProviderEvent::Text("{\"command\": \"show ver".into()))
        );
        assert_eq!(tool_call_event("run_command", "{\"command\":\"x\"}"), None);
        assert_eq!(
            tool_call_event(PROPOSE_COMMAND_TOOL, "{\"command\":\" show ver \"}"),
            Some(ProviderEvent::Proposal(RawProposal {
                command: "show ver".into(),
                rationale: String::new()
            }))
        );
    }

    #[test]
    fn anthropic_error_events_map_to_typed_errors() {
        let mut decoder = decoder(Wire::Anthropic);
        let err = decoder
            .frame(&frame(
                r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
            ))
            .unwrap_err();
        assert!(matches!(err, ProviderError::Unavailable { .. }));
    }

    #[test]
    fn openai_without_done_but_with_a_finish_reason_completes() {
        let mut decoder = decoder(Wire::OpenAi);
        decoder
            .frame(&frame(
                r#"{"choices":[{"delta":{"content":"hi"},"finish_reason":"stop"}]}"#,
            ))
            .unwrap();
        let tail = decoder.end_without_terminator().unwrap();
        assert_eq!(tail, vec![ProviderEvent::Done]);
        let mut truncated = super::decoder(Wire::OpenAi);
        truncated
            .frame(&frame(r#"{"choices":[{"delta":{"content":"hi"}}]}"#))
            .unwrap();
        assert!(truncated.end_without_terminator().is_err());
    }

    #[test]
    fn ollama_object_arguments_become_a_proposal() {
        let events = run(
            Wire::Ollama,
            &[
                r#"{"message":{"role":"assistant","content":"","tool_calls":[{"function":{"name":"propose_command","arguments":{"command":"show ip route","rationale":"routes"}}}]},"done":false}"#,
                r#"{"done":true,"prompt_eval_count":3,"eval_count":4}"#,
            ],
        );
        assert_eq!(
            events,
            vec![
                ProviderEvent::Proposal(RawProposal {
                    command: "show ip route".into(),
                    rationale: "routes".into()
                }),
                ProviderEvent::Usage(Usage {
                    input: 3,
                    output: 4,
                    estimated: false
                }),
                ProviderEvent::Done
            ]
        );
    }
}
