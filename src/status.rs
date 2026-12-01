//! Application status shown in the colophon (DESIGN.md §3): cursor read-outs and messages.
//!
//! Every transient message goes here, never to toasts (DESIGN.md §2).

use gpui::{App, Global, SharedString};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Message {
    pub severity: Severity,
    pub text: SharedString,
}

/// Messages and read-outs for the colophon.
#[derive(Default)]
pub struct Status {
    /// Newest last. Bounded so a noisy source can't grow it without limit.
    messages: Vec<Message>,
    pub cursor: Option<[i32; 3]>,
    pub block: Option<SharedString>,
    pub selection: Option<[u32; 3]>,
}

impl Global for Status {}

const HISTORY: usize = 64;

impl Status {
    pub fn init(cx: &mut App) {
        cx.set_global(Self::default());
    }

    /// Posts a message and redraws every window.
    pub fn post(severity: Severity, text: impl Into<SharedString>, cx: &mut App) {
        let message = Message {
            severity,
            text: text.into(),
        };
        let status = cx.default_global::<Self>();
        if status.messages.len() >= HISTORY {
            status.messages.remove(0);
        }
        status.messages.push(message);
        cx.refresh_windows();
    }

    pub fn latest(&self) -> Option<&Message> {
        self.messages.last()
    }

    /// The newest message at warning level or above, for the colophon to keep visible.
    pub fn latest_problem(&self) -> Option<&Message> {
        self.messages
            .iter()
            .rev()
            .find(|message| matches!(message.severity, Severity::Warning | Severity::Error))
    }
}
