use super::*;
use adroit_protocol::{
    Content, EventKind, PlanItem, PlanSource, PlanStatus, Question, Reply, Role,
};

fn event(seq: u64, kind: EventKind) -> SessionEvent {
    SessionEvent { seq, at: 0, kind }
}

fn key(name: &str) -> Key {
    Key::new(name)
}

/// A conversation told `kinds`, numbered from 1.
fn told(kinds: Vec<EventKind>) -> Conversation {
    let mut conversation = Conversation::default();
    for (n, kind) in kinds.into_iter().enumerate() {
        conversation.apply(&event(n as u64 + 1, kind));
    }
    conversation
}

fn said(message: &str, role: Role, text: &str) -> Vec<EventKind> {
    vec![
        EventKind::MessageStarted {
            message: message.into(),
            role,
        },
        EventKind::MessageDelta {
            message: message.into(),
            content: Content::Text { text: text.into() },
        },
        EventKind::MessageEnded {
            message: message.into(),
        },
    ]
}

fn turn(turn: &str, inner: Vec<EventKind>) -> Vec<EventKind> {
    std::iter::once(EventKind::TurnStarted { turn: turn.into() })
        .chain(inner)
        .chain([EventKind::TurnEnded {
            turn: turn.into(),
            usage: None,
        }])
        .collect()
}

/// Two turns: a prompt, a reply with a code block, a tool call and an ask in
/// the first; a prompt and a reply in the second.
fn sample() -> Conversation {
    let first = turn(
        "t1",
        [
            said("u1", Role::User, "list the files"),
            said(
                "a1",
                Role::Assistant,
                "Run this:\n```sh\nls -la\n```\nthen this:\n```\npwd\n```\n",
            ),
            vec![
                EventKind::ToolCalled {
                    tool: "x1".into(),
                    parent: None,
                    name: "Bash".into(),
                    input: serde_json::json!({"command": "ls"}),
                },
                EventKind::ToolFinished {
                    tool: "x1".into(),
                    output: "Cargo.toml\nsrc\n".into(),
                    failed: false,
                    diffs: Vec::new(),
                },
                EventKind::Asked {
                    ask: "k1".into(),
                    question: Question::Permission {
                        tool: "Bash".into(),
                        summary: "rm -rf target".into(),
                    },
                },
            ],
        ]
        .concat(),
    );
    let second = turn(
        "t2",
        [
            said("u2", Role::User, "and the tests"),
            said("a2", Role::Assistant, "They pass."),
        ]
        .concat(),
    );
    told([first, second].concat())
}

#[test]
fn a_message_is_told_in_pieces_and_kept_whole() {
    let conversation = told(vec![
        EventKind::MessageStarted {
            message: "m".into(),
            role: Role::Assistant,
        },
        EventKind::MessageDelta {
            message: "m".into(),
            content: Content::Thinking { text: "hmm".into() },
        },
        EventKind::MessageDelta {
            message: "m".into(),
            content: Content::Text { text: "Hel".into() },
        },
        EventKind::MessageDelta {
            message: "m".into(),
            content: Content::Text { text: "lo".into() },
        },
    ]);
    let [Part::Message(message)] = conversation.parts() else {
        panic!("one message: {:?}", conversation.parts());
    };
    assert_eq!(message.text, "Hello");
    assert_eq!(message.thinking, "hmm");
    assert!(!message.done);
}

#[test]
fn an_event_already_applied_or_out_of_order_changes_nothing() {
    let mut conversation = Conversation::default();
    let start = event(1, EventKind::TurnStarted { turn: "t".into() });
    assert!(conversation.apply(&start));
    assert!(!conversation.apply(&start));
    assert_eq!(conversation.parts().len(), 1);
    assert_eq!(conversation.seq(), 1);
}

#[test]
fn a_tool_s_result_and_an_ask_s_answer_land_on_what_they_answer() {
    let mut conversation = sample();
    let next = conversation.seq() + 1;
    conversation.apply(&event(
        next,
        EventKind::AskClosed {
            ask: "k1".into(),
            answer: Some(Reply::Allow { always: false }),
        },
    ));
    let tool = conversation
        .parts()
        .iter()
        .find_map(|p| match p {
            Part::Tool(tool) => Some(tool),
            _ => None,
        })
        .unwrap();
    assert_eq!(tool.output.as_deref(), Some("Cargo.toml\nsrc\n"));
    let ask = conversation
        .parts()
        .iter()
        .find_map(|p| match p {
            Part::Ask(ask) => Some(ask),
            _ => None,
        })
        .unwrap();
    assert_eq!(ask.answer, Some(Reply::Allow { always: false }));
    assert!(!ask.open);
    assert!(conversation.open_asks().is_empty());
}

#[test]
fn a_plan_is_the_latest_one_told_and_the_queue_what_waits() {
    let conversation = told(vec![
        EventKind::Plan {
            source: PlanSource::Agent,
            items: vec![PlanItem {
                title: "old".into(),
                status: PlanStatus::Pending,
            }],
        },
        EventKind::Plan {
            source: PlanSource::Agent,
            items: vec![PlanItem {
                title: "new".into(),
                status: PlanStatus::InProgress,
            }],
        },
        EventKind::Queued {
            id: "q1".into(),
            delivery: adroit_protocol::Delivery::FollowUp,
            text: "next".into(),
        },
        EventKind::Queued {
            id: "q2".into(),
            delivery: adroit_protocol::Delivery::Steer,
            text: "now".into(),
        },
        EventKind::Dequeued { id: "q1".into() },
    ]);
    assert_eq!(conversation.plan().unwrap().1[0].title, "new");
    let queued: Vec<_> = conversation
        .queue()
        .iter()
        .map(|q| q.text.as_str())
        .collect();
    assert_eq!(queued, ["now"]);
}

#[test]
fn code_blocks_are_read_out_of_a_message_with_their_language() {
    let blocks = code_blocks("Run:\n```sh\nls -la\n```\nand\n```\npwd\n```\nunclosed\n```\nx");
    assert_eq!(
        blocks,
        [
            CodeBlock {
                language: Some("sh".into()),
                code: "ls -la\n".into()
            },
            CodeBlock {
                language: None,
                code: "pwd\n".into()
            },
        ]
    );
}

#[test]
fn j_and_k_step_through_every_part_and_gg_and_g_go_to_the_ends() {
    let conversation = sample();
    let mut keys = Keys::default();
    assert_eq!(keys.at, At::default());
    keys.press(&conversation, key("j"));
    assert_eq!(keys.at.part, 1);
    keys.press(&conversation, key("G"));
    assert_eq!(keys.at.part, conversation.parts().len() - 1);
    keys.press(&conversation, key("k"));
    assert_eq!(keys.at.part, conversation.parts().len() - 2);
    keys.press(&conversation, key("g"));
    keys.press(&conversation, key("g"));
    assert_eq!(keys.at.part, 0);
}

#[test]
fn motions_go_by_turns_messages_tool_calls_and_asks() {
    let conversation = sample();
    let kind = |keys: &Keys| conversation.parts()[keys.at.part].kind();
    let mut keys = Keys::default();
    keys.press(&conversation, key("]"));
    keys.press(&conversation, key("t"));
    assert_eq!(kind(&keys), PartKind::Tool);
    keys.press(&conversation, key("]"));
    keys.press(&conversation, key("a"));
    assert_eq!(kind(&keys), PartKind::Ask);
    keys.press(&conversation, key("]"));
    keys.press(&conversation, key("]"));
    assert_eq!(kind(&keys), PartKind::Turn);
    assert!(keys.at.part > 0);
    keys.press(&conversation, key("}"));
    assert_eq!(kind(&keys), PartKind::Message);
    for _ in 0..4 {
        keys.press(&conversation, key("["));
    }
    assert_eq!(keys.at.part, 0, "back to its own turn, then the first");
    keys.press(&conversation, key("2"));
    keys.press(&conversation, key("}"));
    let Part::Message(message) = &conversation.parts()[keys.at.part] else {
        panic!("a message");
    };
    assert_eq!(message.id, "a1", "a count repeats the motion");
}

#[test]
fn a_motion_with_nothing_more_to_go_to_stays() {
    let conversation = sample();
    let mut keys = Keys::default();
    keys.press(&conversation, key("["));
    keys.press(&conversation, key("a"));
    assert_eq!(keys.at.part, 0);
}

#[test]
fn code_block_motions_step_into_messages_and_between_them() {
    let conversation = sample();
    let mut keys = Keys::default();
    keys.press(&conversation, key("]"));
    keys.press(&conversation, key("b"));
    let Part::Message(message) = &conversation.parts()[keys.at.part] else {
        panic!("a message");
    };
    assert_eq!((message.id.as_str(), keys.at.block), ("a1", Some(0)));
    keys.press(&conversation, key("]"));
    keys.press(&conversation, key("b"));
    assert_eq!(keys.at.block, Some(1));
    keys.press(&conversation, key("["));
    keys.press(&conversation, key("b"));
    assert_eq!(keys.at.block, Some(0));
}

#[test]
fn y_yanks_the_part_under_the_cursor_or_its_code_block() {
    let conversation = sample();
    let mut keys = Keys::default();
    keys.press(&conversation, key("]"));
    keys.press(&conversation, key("b"));
    assert_eq!(
        keys.press(&conversation, key("y")),
        Some(Did::Yank("ls -la\n".into()))
    );
    keys.press(&conversation, key("]"));
    keys.press(&conversation, key("t"));
    assert_eq!(
        keys.press(&conversation, key("y")),
        Some(Did::Yank("Cargo.toml\nsrc\n".into()))
    );
    keys.press(&conversation, key("g"));
    keys.press(&conversation, key("g"));
    keys.press(&conversation, key("j"));
    assert_eq!(
        keys.press(&conversation, key("y")),
        Some(Did::Yank("list the files".into()))
    );
}

#[test]
fn a_search_finds_the_next_part_holding_the_text_and_n_goes_on() {
    let conversation = sample();
    let mut keys = Keys::default();
    assert_eq!(keys.press(&conversation, key("/")), Some(Did::Search));
    keys.search(&conversation, "the ");
    let Part::Message(first) = &conversation.parts()[keys.at.part] else {
        panic!("a message");
    };
    assert_eq!(first.id, "u1");
    keys.press(&conversation, key("n"));
    let Part::Message(second) = &conversation.parts()[keys.at.part] else {
        panic!("a message");
    };
    assert_eq!(second.id, "u2");
    keys.press(&conversation, key("N"));
    let Part::Message(back) = &conversation.parts()[keys.at.part] else {
        panic!("a message");
    };
    assert_eq!(back.id, "u1");
    keys.search(&conversation, "no such text");
    let Part::Message(stayed) = &conversation.parts()[keys.at.part] else {
        panic!("a message");
    };
    assert_eq!(stayed.id, "u1", "an unfound search stays");
}

#[test]
fn a_mark_is_kept_by_the_part_and_a_jump_goes_back_with_two_quotes() {
    let mut conversation = sample();
    let mut keys = Keys::default();
    keys.press(&conversation, key("]"));
    keys.press(&conversation, key("t"));
    let tool = keys.at.part;
    keys.press(&conversation, key("m"));
    keys.press(&conversation, key("x"));
    keys.press(&conversation, key("G"));
    let end = keys.at.part;
    keys.press(&conversation, key("'"));
    keys.press(&conversation, key("x"));
    assert_eq!(keys.at.part, tool);
    keys.press(&conversation, key("'"));
    keys.press(&conversation, key("'"));
    assert_eq!(keys.at.part, end, "back where the jump left");
    // More of the conversation told keeps the mark on its part.
    let next = conversation.seq() + 1;
    conversation.apply(&event(next, EventKind::TurnStarted { turn: "t3".into() }));
    keys.press(&conversation, key("'"));
    keys.press(&conversation, key("x"));
    assert_eq!(keys.at.part, tool);
}

#[test]
fn an_open_ask_is_answered_from_the_keys() {
    let conversation = sample();
    let mut keys = Keys::default();
    keys.press(&conversation, key("]"));
    keys.press(&conversation, key("a"));
    assert_eq!(
        keys.press(&conversation, key("a")),
        Some(Did::Answer {
            ask: "k1".into(),
            reply: Reply::Allow { always: false }
        })
    );
    assert_eq!(
        keys.press(&conversation, key("A")),
        Some(Did::Answer {
            ask: "k1".into(),
            reply: Reply::Allow { always: true }
        })
    );
    assert_eq!(
        keys.press(&conversation, key("d")),
        Some(Did::Answer {
            ask: "k1".into(),
            reply: Reply::Deny { reason: None }
        })
    );
}

#[test]
fn a_choice_is_answered_by_its_number_and_an_input_asks_for_text() {
    let conversation = told(vec![
        EventKind::Asked {
            ask: "c".into(),
            question: Question::Choice {
                prompt: "which?".into(),
                options: vec!["one".into(), "two".into()],
                multiple: false,
            },
        },
        EventKind::Asked {
            ask: "i".into(),
            question: Question::Input {
                prompt: "name?".into(),
            },
        },
    ]);
    let mut keys = Keys::default();
    assert_eq!(
        keys.press(&conversation, key("2")),
        Some(Did::Answer {
            ask: "c".into(),
            reply: Reply::Chosen { indices: vec![1] }
        })
    );
    assert_eq!(keys.press(&conversation, key("3")), None, "no third option");
    keys.press(&conversation, key("j"));
    assert_eq!(
        keys.press(&conversation, key("i")),
        Some(Did::Input { ask: "i".into() })
    );
}

#[test]
fn the_first_open_ask_is_gone_to_with_a_key_from_anywhere() {
    let conversation = sample();
    let mut keys = Keys::default();
    keys.press(&conversation, key("g"));
    keys.press(&conversation, key("a"));
    assert_eq!(conversation.parts()[keys.at.part].kind(), PartKind::Ask);
}

#[test]
fn an_unknown_key_does_nothing_and_clears_what_was_pending() {
    let conversation = sample();
    let mut keys = Keys::default();
    keys.press(&conversation, key("]"));
    assert_eq!(keys.press(&conversation, key("q")), None);
    keys.press(&conversation, key("t"));
    assert_eq!(keys.at.part, 0, "t alone is no motion");
}
