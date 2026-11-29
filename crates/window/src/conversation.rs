//! The console of a session the server drives, drawn from its events: its
//! conversation part by part, the part the keys are on marked and kept in
//! sight, its plan and queue, and the line typed at its foot.

use adroit_client_core::conversation::{
    Ask, Conversation, Message, Part, Tool, TurnStatus, code_blocks, question_text,
};
use adroit_client_core::driven::{Driven, Line, Tui};
use adroit_model::EnvironmentId;
use adroit_protocol::{PlanStatus, Question, Reply, Role};
use dioxus::prelude::*;

use crate::bridge::AppCtx;

/// How many lines of what a tool gave back are shown.
const OUTPUT_LINES: usize = 12;

#[component]
pub(crate) fn ConversationView(environment: EnvironmentId, id: String, focused: bool) -> Element {
    let app = use_context::<AppCtx>();
    // Keep the part the keys are on in sight, after it is drawn.
    use_effect(move || {
        let _ = app.driven.read();
        document::eval(
            "requestAnimationFrame(() => document.querySelectorAll('.conversation .part.at')
               .forEach((p) => p.scrollIntoView({ block: 'nearest' })));",
        );
    });
    let driven = app.driven.read();
    let Some(session) = driven.get(&environment, &id) else {
        return rsx! {
            div { class: "conversation empty", "The session is not listed by its server." }
        };
    };
    let at = session.keys.at;
    let parts = session.conversation.parts();
    let class = if focused {
        "conversation focused"
    } else {
        "conversation"
    };
    rsx! {
        div { class,
            div { class: "parts",
                if parts.is_empty() {
                    div { class: "empty",
                        if session.caught_up { "Nothing said yet. Write below to start." } else { "Reading the conversation…" }
                    }
                }
                for (n, part) in parts.iter().enumerate() {
                    PartView {
                        key: "{n}",
                        part: part.clone(),
                        at: n == at.part,
                        block: if n == at.part { at.block } else { None },
                    }
                }
            }
            Foot { session: session.clone() }
        }
    }
}

#[component]
fn PartView(part: Part, at: bool, block: Option<usize>) -> Element {
    let mark = if at { " at" } else { "" };
    match part {
        Part::Turn(turn) => {
            let (class, said) = match &turn.status {
                TurnStatus::Running => ("running", "working…".to_string()),
                TurnStatus::Ended(Some(usage)) => (
                    "ended",
                    format!("{} in · {} out", usage.input_tokens, usage.output_tokens),
                ),
                TurnStatus::Ended(None) => ("ended", String::new()),
                TurnStatus::Interrupted => ("interrupted", "interrupted".into()),
                TurnStatus::Failed(error) => ("failed", format!("failed: {error}")),
            };
            rsx! {
                div { class: "part turn {class}{mark}", span { "{said}" } }
            }
        }
        Part::Message(message) => rsx! { MessageView { message, mark, block } },
        Part::Tool(tool) => rsx! { ToolView { tool, mark } },
        Part::Ask(ask) => rsx! { AskView { ask, mark } },
        // What the agent said that fits no part is shown by what it is, one
        // line each, and whole only under the cursor: an agent tells many.
        Part::Other { agent, raw } => {
            let what = raw
                .get("method")
                .or_else(|| raw.get("type"))
                .and_then(|w| w.as_str())
                .map(str::to_string)
                .unwrap_or_else(|| agent.clone());
            rsx! {
                div { class: "part other{mark}",
                    span { class: "what", "{agent} · {what}" }
                    if at { pre { "{raw}" } }
                }
            }
        }
    }
}

#[component]
fn MessageView(message: Message, mark: &'static str, block: Option<usize>) -> Element {
    let (who, class) = match message.role {
        Role::User => ("you", "user"),
        Role::Assistant => ("agent", "assistant"),
    };
    let pieces = pieces(&message.text);
    rsx! {
        div { class: "part message {class}{mark}",
            span { class: "who", "{who}" }
            if !message.thinking.is_empty() {
                details { class: "thinking",
                    summary { "thinking" }
                    div { class: "text", "{message.thinking}" }
                }
            }
            for (n, piece) in pieces.into_iter().enumerate() {
                match piece {
                    Piece::Text(text) => rsx! { div { key: "{n}", class: "text", "{text}" } },
                    Piece::Code(index, language, code) => {
                        let chosen = if block == Some(index) { " at" } else { "" };
                        rsx! {
                            div { key: "{n}", class: "code{chosen}",
                                if let Some(language) = language { span { class: "language", "{language}" } }
                                pre { "{code}" }
                            }
                        }
                    }
                }
            }
            for (n, (media, data)) in message.images.iter().enumerate() {
                img { key: "img-{n}", class: "image", src: "data:{media};base64,{data}" }
            }
            if !message.done { span { class: "streaming", "…" } }
        }
    }
}

/// A message's text cut at its fenced code blocks.
enum Piece {
    Text(String),
    /// The code block numbered so among the message's, its language and code.
    Code(usize, Option<String>, String),
}

fn pieces(text: &str) -> Vec<Piece> {
    let blocks = code_blocks(text);
    let mut out = Vec::new();
    let mut prose = String::new();
    let mut inside = false;
    let mut index = 0;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            if inside {
                let block = blocks.get(index);
                out.push(Piece::Code(
                    index,
                    block.and_then(|b| b.language.clone()),
                    block.map(|b| b.code.clone()).unwrap_or_default(),
                ));
                index += 1;
            } else if !prose.trim().is_empty() {
                out.push(Piece::Text(std::mem::take(&mut prose)));
            } else {
                prose.clear();
            }
            inside = !inside;
            continue;
        }
        if !inside {
            prose.push_str(line);
        }
    }
    if !prose.trim().is_empty() {
        out.push(Piece::Text(prose));
    }
    out
}

#[component]
fn ToolView(tool: Tool, mark: &'static str) -> Element {
    let input = match tool.input.get("command").and_then(|c| c.as_str()) {
        Some(command) => command.to_string(),
        None => tool.input.to_string(),
    };
    let state = match (&tool.output, tool.failed) {
        (None, _) => " running",
        (Some(_), true) => " failed",
        (Some(_), false) => "",
    };
    let output = tool.output.as_deref().map(|output| {
        let lines: Vec<&str> = output.lines().collect();
        let shown = lines.len().min(OUTPUT_LINES);
        let more = lines.len() - shown;
        (lines[..shown].join("\n"), more)
    });
    rsx! {
        div { class: "part tool{state}{mark}",
            div { class: "call",
                span { class: "name", "{tool.name}" }
                span { class: "input", "{input}" }
            }
            if let Some((output, more)) = output {
                pre { class: "output", "{output}" }
                if more > 0 { span { class: "more", "{more} more lines" } }
            }
            for diff in tool.diffs.iter() {
                div { class: "diff",
                    span { class: "path", "{diff.path}" }
                    pre { "{diff.patch}" }
                }
            }
        }
    }
}

#[component]
fn AskView(ask: Ask, mark: &'static str) -> Element {
    let question = question_text(&ask.question);
    let keys = match &ask.question {
        Question::Permission { .. } => "a allow · A always · d deny".to_string(),
        Question::Choice { options, .. } => {
            let numbers: Vec<String> = options
                .iter()
                .enumerate()
                .map(|(n, option)| format!("{} {option}", n + 1))
                .collect();
            format!("{} · d deny", numbers.join(" · "))
        }
        Question::Input { .. } => "i answer · d deny".to_string(),
    };
    let answer = ask.answer.as_ref().map(|reply| match reply {
        Reply::Allow { always: true } => "allowed always".to_string(),
        Reply::Allow { always: false } => "allowed".to_string(),
        Reply::Deny { .. } => "denied".to_string(),
        Reply::Chosen { indices } => format!("chose {indices:?}"),
        Reply::Text { text } => format!("answered: {text}"),
    });
    let open = if ask.open { " open" } else { "" };
    rsx! {
        div { class: "part ask{open}{mark}",
            span { class: "who", "asks" }
            div { class: "question", "{question}" }
            if ask.open {
                div { class: "keys", "{keys}" }
            } else if let Some(answer) = answer {
                div { class: "answer", "{answer}" }
            }
        }
    }
}

/// The plan, the prompts waiting, and the line typed or what holds the
/// session, under the conversation.
#[component]
fn Foot(session: Driven) -> Element {
    let conversation: &Conversation = &session.conversation;
    let plan = conversation.plan().map(|(_, items)| items.clone());
    let queue: Vec<String> = conversation
        .queue()
        .iter()
        .map(|q| q.text.clone())
        .collect();
    let line = match &session.line {
        Some(Line::Search(text)) => Some(format!("/{text}")),
        Some(Line::Input { text, .. }) => Some(format!("answer: {text}")),
        None => None,
    };
    let held = match &session.tui {
        Some(Tui::Asked(_)) | Some(Tui::Starting) => Some("Opening in its agent's TUI…"),
        Some(Tui::Open(_)) => {
            Some("Open in its agent's TUI; it takes nothing here until that ends")
        }
        None => None,
    };
    rsx! {
        div { class: "foot",
            if let Some(items) = plan {
                div { class: "plan",
                    for (n, item) in items.iter().enumerate() {
                        div {
                            key: "{n}",
                            class: match item.status {
                                PlanStatus::Completed => "item done",
                                PlanStatus::InProgress => "item doing",
                                _ => "item",
                            },
                            "{item.title}"
                        }
                    }
                }
            }
            for (n, text) in queue.iter().enumerate() {
                div { key: "q{n}", class: "queued", "waiting: {text}" }
            }
            if let Some(held) = held { div { class: "held", "{held}" } }
            if let Some(line) = line { div { class: "line", "{line}" } }
        }
    }
}
