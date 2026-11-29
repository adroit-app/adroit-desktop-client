//! A session's conversation as the console draws it, built from the events
//! the server logs for it, and the keys that move over it in Vim's grammar:
//! motions over turns, messages, tool calls, code blocks and asks, yanking,
//! search, marks and jumping back, and answering an ask.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};

use adroit_model::Key;
use adroit_protocol::{
    Delivery, EventKind, FileDiff, PlanItem, PlanSource, Question, Reply, Role, SessionEvent,
    SessionState, Usage,
};

/// How a turn stands.
#[derive(Debug, Clone, PartialEq)]
pub enum TurnStatus {
    Running,
    Ended(Option<Usage>),
    Interrupted,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Turn {
    pub id: String,
    pub status: TurnStatus,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub id: String,
    pub role: Role,
    pub text: String,
    pub thinking: String,
    /// The images it carries, by media type and base64 data.
    pub images: Vec<(String, String)>,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub id: String,
    pub parent: Option<String>,
    pub name: String,
    pub input: serde_json::Value,
    /// What it gave back, none while it runs.
    pub output: Option<String>,
    pub failed: bool,
    pub diffs: Vec<FileDiff>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub id: String,
    pub question: Question,
    pub open: bool,
    pub answer: Option<Reply>,
}

/// One part of the conversation, in the order it was told.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// Where a turn begins.
    Turn(Turn),
    Message(Message),
    Tool(Tool),
    Ask(Ask),
    /// What the agent said that fits no part, as it said it.
    Other {
        agent: String,
        raw: serde_json::Value,
    },
}

/// What a part is, for motions to go by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    Turn,
    Message,
    Tool,
    Ask,
    Other,
}

impl Part {
    pub fn kind(&self) -> PartKind {
        match self {
            Part::Turn(_) => PartKind::Turn,
            Part::Message(_) => PartKind::Message,
            Part::Tool(_) => PartKind::Tool,
            Part::Ask(_) => PartKind::Ask,
            Part::Other { .. } => PartKind::Other,
        }
    }

    /// What the part is known by, which stays as the conversation grows.
    fn id(&self) -> String {
        match self {
            Part::Turn(turn) => format!("turn/{}", turn.id),
            Part::Message(message) => format!("message/{}", message.id),
            Part::Tool(tool) => format!("tool/{}", tool.id),
            Part::Ask(ask) => format!("ask/{}", ask.id),
            Part::Other { agent, raw } => format!("other/{agent}/{raw}"),
        }
    }

    /// The text a search reads and a yank takes.
    pub fn text(&self) -> String {
        match self {
            Part::Turn(_) => String::new(),
            Part::Message(message) => message.text.clone(),
            Part::Tool(tool) => tool
                .output
                .clone()
                .unwrap_or_else(|| tool.input.to_string()),
            Part::Ask(ask) => question_text(&ask.question),
            Part::Other { raw, .. } => raw.to_string(),
        }
    }
}

/// What an ask asks, as a line.
pub fn question_text(question: &Question) -> String {
    match question {
        Question::Permission { tool, summary } => format!("{tool}: {summary}"),
        Question::Choice {
            prompt, options, ..
        } => format!("{prompt} {}", options.join(" / ")),
        Question::Input { prompt } => prompt.clone(),
    }
}

/// A prompt waiting to reach the agent.
#[derive(Debug, Clone, PartialEq)]
pub struct Queued {
    pub id: String,
    pub delivery: Delivery,
    pub text: String,
}

/// A session's conversation, as its events leave it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Conversation {
    parts: Vec<Part>,
    /// Where each part is, by what it is known by.
    index: HashMap<String, usize>,
    plan: Option<(PlanSource, Vec<PlanItem>)>,
    queue: Vec<Queued>,
    state: SessionState,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    pub commands: Vec<String>,
    /// The agent's own id for the conversation.
    pub conversation: Option<String>,
}

impl Conversation {
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// The last event applied.
    pub fn seq(&self) -> u64 {
        self.state.seq
    }

    pub fn plan(&self) -> Option<&(PlanSource, Vec<PlanItem>)> {
        self.plan.as_ref()
    }

    pub fn queue(&self) -> &[Queued] {
        &self.queue
    }

    pub fn open_asks(&self) -> &BTreeMap<String, Question> {
        &self.state.asks
    }

    pub fn is_working(&self) -> bool {
        self.state.is_working()
    }

    /// Applies `event`, the next of the log; one already applied changes
    /// nothing.
    pub fn apply(&mut self, event: &SessionEvent) -> bool {
        if !self.state.apply(event) {
            return false;
        }
        match &event.kind {
            EventKind::TurnStarted { turn } => self.push(Part::Turn(Turn {
                id: turn.clone(),
                status: TurnStatus::Running,
            })),
            EventKind::TurnEnded { turn, usage } => {
                self.turn(turn, TurnStatus::Ended(usage.clone()))
            }
            EventKind::TurnInterrupted { turn } => self.turn(turn, TurnStatus::Interrupted),
            EventKind::TurnFailed { turn, error } => {
                self.turn(turn, TurnStatus::Failed(error.clone()))
            }
            EventKind::MessageStarted { message, role } => self.push(Part::Message(Message {
                id: message.clone(),
                role: *role,
                text: String::new(),
                thinking: String::new(),
                images: Vec::new(),
                done: false,
            })),
            EventKind::MessageDelta { message, content } => {
                if let Some(Part::Message(message)) = self.find(&format!("message/{message}")) {
                    match content {
                        adroit_protocol::Content::Text { text } => message.text.push_str(text),
                        adroit_protocol::Content::Thinking { text } => {
                            message.thinking.push_str(text)
                        }
                        adroit_protocol::Content::Image { media_type, data } => {
                            message.images.push((media_type.clone(), data.clone()))
                        }
                    }
                }
            }
            EventKind::MessageEnded { message } => {
                if let Some(Part::Message(message)) = self.find(&format!("message/{message}")) {
                    message.done = true;
                }
            }
            EventKind::ToolCalled {
                tool,
                parent,
                name,
                input,
            } => self.push(Part::Tool(Tool {
                id: tool.clone(),
                parent: parent.clone(),
                name: name.clone(),
                input: input.clone(),
                output: None,
                failed: false,
                diffs: Vec::new(),
            })),
            EventKind::ToolFinished {
                tool,
                output,
                failed,
                diffs,
            } => {
                if let Some(Part::Tool(tool)) = self.find(&format!("tool/{tool}")) {
                    tool.output = Some(output.clone());
                    tool.failed = *failed;
                    tool.diffs = diffs.clone();
                }
            }
            EventKind::Asked { ask, question } => self.push(Part::Ask(Ask {
                id: ask.clone(),
                question: question.clone(),
                open: true,
                answer: None,
            })),
            EventKind::AskClosed { ask, answer } => {
                if let Some(Part::Ask(ask)) = self.find(&format!("ask/{ask}")) {
                    ask.open = false;
                    ask.answer = answer.clone();
                }
            }
            EventKind::Plan { source, items } => self.plan = Some((*source, items.clone())),
            EventKind::Queued { id, delivery, text } => self.queue.push(Queued {
                id: id.clone(),
                delivery: *delivery,
                text: text.clone(),
            }),
            EventKind::Dequeued { id } => self.queue.retain(|queued| &queued.id != id),
            EventKind::Meta {
                model,
                permission_mode,
                commands,
                conversation,
            } => {
                if model.is_some() {
                    self.model = model.clone();
                }
                if permission_mode.is_some() {
                    self.permission_mode = permission_mode.clone();
                }
                if let Some(commands) = commands {
                    self.commands = commands.clone();
                }
                if conversation.is_some() {
                    self.conversation = conversation.clone();
                }
            }
            EventKind::Other { agent, raw } => self.push(Part::Other {
                agent: agent.clone(),
                raw: raw.clone(),
            }),
        }
        true
    }

    fn push(&mut self, part: Part) {
        self.index.insert(part.id(), self.parts.len());
        self.parts.push(part);
    }

    fn find(&mut self, id: &str) -> Option<&mut Part> {
        let at = *self.index.get(id)?;
        self.parts.get_mut(at)
    }

    fn turn(&mut self, turn: &str, status: TurnStatus) {
        if let Some(Part::Turn(turn)) = self.find(&format!("turn/{turn}")) {
            turn.status = status;
        }
    }

    /// Where the part known by `id` is now.
    fn at_id(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }
}

/// A fenced code block of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeBlock {
    pub language: Option<String>,
    pub code: String,
}

/// The closed fenced code blocks of `text`, in order.
pub fn code_blocks(text: &str) -> Vec<CodeBlock> {
    let mut blocks = Vec::new();
    let mut open: Option<(Option<String>, String)> = None;
    for line in text.split_inclusive('\n') {
        let fence = line.trim_end_matches(['\n', '\r']).trim_start();
        match open.take() {
            None => {
                if let Some(language) = fence.strip_prefix("```") {
                    let language = language.trim();
                    open = Some((
                        (!language.is_empty()).then(|| language.to_string()),
                        String::new(),
                    ));
                }
            }
            Some((language, code)) if fence == "```" => {
                blocks.push(CodeBlock { language, code });
            }
            Some((language, mut code)) => {
                code.push_str(line);
                open = Some((language, code));
            }
        }
    }
    blocks
}

/// Where the cursor is: a part, and a code block of it when one is chosen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct At {
    pub part: usize,
    pub block: Option<usize>,
}

/// What a key did that the window carries out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Did {
    /// Put this text on the clipboard.
    Yank(String),
    /// Ask for the text of a search.
    Search,
    /// Answer the ask.
    Answer { ask: String, reply: Reply },
    /// Ask for the text that answers the ask.
    Input { ask: String },
}

/// The console's keys over a conversation: where the cursor is and what
/// was typed of a key not complete yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Keys {
    pub at: At,
    /// The count typed before a motion.
    count: Option<usize>,
    /// The first key of a two-key binding.
    pending: Option<String>,
    /// Marks, by their letter, kept by the part they were set on.
    marks: HashMap<char, (String, Option<usize>)>,
    /// Where the last jump left from.
    jumped_from: Option<(String, Option<usize>)>,
    /// The last search, and whether it went forward.
    searched: Option<(String, bool)>,
}

/// Which way a motion goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Forward,
    Back,
}

impl Keys {
    /// Takes `key` over `conversation`, moving the cursor, and what it did
    /// for the window to carry out.
    pub fn press(&mut self, conversation: &Conversation, key: Key) -> Option<Did> {
        let name = key.key.as_str();
        let parts = conversation.parts();
        if parts.is_empty() {
            self.pending = None;
            return None;
        }
        self.at.part = self.at.part.min(parts.len() - 1);
        if let Some(first) = self.pending.take() {
            return self.second(conversation, &first, name);
        }
        if let Some(digit) = name.chars().next().and_then(|c| c.to_digit(10))
            && name.chars().count() == 1
            && !key.ctrl
        {
            if self.count.is_none()
                && let Some(did) = self.choose(conversation, digit as usize)
            {
                return Some(did);
            }
            if digit > 0 || self.count.is_some() {
                self.count = Some(self.count.unwrap_or(0) * 10 + digit as usize);
                return None;
            }
        }
        let count = self.count.take().unwrap_or(1);
        match name {
            "j" | "ArrowDown" => self.step(parts.len(), count, Way::Forward),
            "k" | "ArrowUp" => self.step(parts.len(), count, Way::Back),
            "G" => self.jump(conversation, parts.len() - 1, None),
            "}" => self.go(conversation, count, Way::Forward, PartKind::Message),
            "{" => self.go(conversation, count, Way::Back, PartKind::Message),
            "]" | "[" | "g" | "m" | "'" | "`" => {
                self.pending = Some(name.to_string());
                self.count = (count > 1).then_some(count);
            }
            "y" => return self.yank(conversation),
            "/" => return Some(Did::Search),
            "n" => self.search_again(conversation, false),
            "N" => self.search_again(conversation, true),
            "a" | "A" | "d" | "i" => return self.answer(conversation, name),
            _ => {}
        }
        None
    }

    fn second(&mut self, conversation: &Conversation, first: &str, name: &str) -> Option<Did> {
        let count = self.count.take().unwrap_or(1);
        let way = if first == "]" {
            Way::Forward
        } else {
            Way::Back
        };
        match (first, name) {
            ("]" | "[", "]" | "[") if name == first => {
                self.go(conversation, count, way, PartKind::Turn)
            }
            ("]" | "[", "t") => self.go(conversation, count, way, PartKind::Tool),
            ("]" | "[", "a") => self.go(conversation, count, way, PartKind::Ask),
            ("]" | "[", "m") => self.go(conversation, count, way, PartKind::Message),
            ("]" | "[", "b") => self.block(conversation, count, way),
            ("g", "g") => self.jump(conversation, 0, None),
            ("g", "a") => {
                if let Some(at) = conversation
                    .parts()
                    .iter()
                    .position(|part| matches!(part, Part::Ask(ask) if ask.open))
                {
                    self.jump(conversation, at, None);
                }
            }
            ("m", mark) => {
                if let Some(letter) = letter(mark) {
                    let part = conversation.parts()[self.at.part].id();
                    self.marks.insert(letter, (part, self.at.block));
                }
            }
            ("'" | "`", "'" | "`") => {
                if let Some((part, block)) = self.jumped_from.clone()
                    && let Some(at) = conversation.at_id(&part)
                {
                    self.jump(conversation, at, block);
                }
            }
            ("'" | "`", mark) => {
                if let Some(letter) = letter(mark)
                    && let Some((part, block)) = self.marks.get(&letter).cloned()
                    && let Some(at) = conversation.at_id(&part)
                {
                    self.jump(conversation, at, block);
                }
            }
            _ => {}
        }
        None
    }

    fn step(&mut self, len: usize, count: usize, way: Way) {
        self.at.part = match way {
            Way::Forward => (self.at.part + count).min(len - 1),
            Way::Back => self.at.part.saturating_sub(count),
        };
        self.at.block = None;
    }

    /// Goes `count` parts of `kind` `way`, staying where there are none.
    fn go(&mut self, conversation: &Conversation, count: usize, way: Way, kind: PartKind) {
        let parts = conversation.parts();
        let mut at = self.at.part;
        for _ in 0..count {
            let next = match way {
                Way::Forward => (at + 1..parts.len()).find(|&n| parts[n].kind() == kind),
                Way::Back => (0..at).rev().find(|&n| parts[n].kind() == kind),
            };
            match next {
                Some(next) => at = next,
                None => break,
            }
        }
        self.at = At {
            part: at,
            block: None,
        };
    }

    /// Goes `count` code blocks `way`, into and out of messages.
    fn block(&mut self, conversation: &Conversation, count: usize, way: Way) {
        let blocks: Vec<At> = conversation
            .parts()
            .iter()
            .enumerate()
            .flat_map(|(part, p)| {
                let n = match p {
                    Part::Message(message) => code_blocks(&message.text).len(),
                    _ => 0,
                };
                (0..n).map(move |block| At {
                    part,
                    block: Some(block),
                })
            })
            .collect();
        let key = |at: &At| (at.part, at.block.map_or(-1, |b| b as i64));
        let here = key(&self.at);
        let mut chosen = None;
        let mut left = count;
        match way {
            Way::Forward => {
                for at in blocks.iter().filter(|at| key(at) > here) {
                    chosen = Some(*at);
                    left -= 1;
                    if left == 0 {
                        break;
                    }
                }
            }
            Way::Back => {
                for at in blocks.iter().rev().filter(|at| key(at) < here) {
                    chosen = Some(*at);
                    left -= 1;
                    if left == 0 {
                        break;
                    }
                }
            }
        }
        if let Some(at) = chosen {
            self.at = at;
        }
    }

    /// Goes to `part`, remembering where it left for `''`.
    fn jump(&mut self, conversation: &Conversation, part: usize, block: Option<usize>) {
        if let Some(from) = conversation.parts().get(self.at.part) {
            self.jumped_from = Some((from.id(), self.at.block));
        }
        self.at = At { part, block };
    }

    fn yank(&self, conversation: &Conversation) -> Option<Did> {
        let part = conversation.parts().get(self.at.part)?;
        let text = match (part, self.at.block) {
            (Part::Message(message), Some(block)) => {
                code_blocks(&message.text).get(block)?.code.clone()
            }
            (part, _) => part.text(),
        };
        (!text.is_empty()).then_some(Did::Yank(text))
    }

    /// Goes to the next part `pattern` is found in, after the cursor, and
    /// remembers it for `n` and `N`; an unfound one stays.
    pub fn search(&mut self, conversation: &Conversation, pattern: &str) {
        self.searched = Some((pattern.to_string(), true));
        self.find(conversation, pattern, true);
    }

    fn search_again(&mut self, conversation: &Conversation, reverse: bool) {
        if let Some((pattern, forward)) = self.searched.clone() {
            self.find(conversation, &pattern, forward != reverse);
        }
    }

    fn find(&mut self, conversation: &Conversation, pattern: &str, forward: bool) {
        if pattern.is_empty() {
            return;
        }
        let parts = conversation.parts();
        let fold = !pattern.chars().any(char::is_uppercase);
        let holds = |part: &Part| {
            let text = part.text();
            match fold {
                true => text.to_lowercase().contains(&pattern.to_lowercase()),
                false => text.contains(pattern),
            }
        };
        let len = parts.len();
        let found = (1..=len)
            .map(|n| match forward {
                true => (self.at.part + n) % len,
                false => (self.at.part + len - n % len) % len,
            })
            .find(|&n| holds(&parts[n]));
        if let Some(found) = found {
            self.jump(conversation, found, None);
        }
    }

    fn open_ask<'c>(&self, conversation: &'c Conversation) -> Option<&'c Ask> {
        match conversation.parts().get(self.at.part)? {
            Part::Ask(ask) if ask.open => Some(ask),
            _ => None,
        }
    }

    fn choose(&self, conversation: &Conversation, digit: usize) -> Option<Did> {
        let ask = self.open_ask(conversation)?;
        let Question::Choice { options, .. } = &ask.question else {
            return None;
        };
        if digit == 0 || digit > options.len() {
            return None;
        }
        Some(Did::Answer {
            ask: ask.id.clone(),
            reply: Reply::Chosen {
                indices: vec![digit - 1],
            },
        })
    }

    fn answer(&self, conversation: &Conversation, name: &str) -> Option<Did> {
        let ask = self.open_ask(conversation)?;
        let reply = match (&ask.question, name) {
            (Question::Permission { .. }, "a") => Reply::Allow { always: false },
            (Question::Permission { .. }, "A") => Reply::Allow { always: true },
            (_, "d") => Reply::Deny { reason: None },
            (Question::Input { .. }, "i") => {
                return Some(Did::Input {
                    ask: ask.id.clone(),
                });
            }
            _ => return None,
        };
        Some(Did::Answer {
            ask: ask.id.clone(),
            reply,
        })
    }
}

fn letter(name: &str) -> Option<char> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_lowercase() => Some(c),
        _ => None,
    }
}
