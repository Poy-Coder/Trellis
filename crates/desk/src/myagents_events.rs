//! MyAgents V2 wire format. Parse the envelope once per consumer and
//! borrow payloads, so turn status, task updates and public text readers
//! only decode the fields they actually need.
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::value::RawValue;

#[derive(Deserialize)]
pub(super) struct Record<T> {
    pub batch: Option<Batch<T>>,
}
#[derive(Deserialize)]
pub(super) struct Batch<T> {
    pub operations: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Event<'a> {
    pub kind: &'a str,
    subagent_tool_id: Option<&'a RawValue>,
    message: Option<&'a RawValue>,
    pub message_id: Option<&'a str>,
    pub message_ids: Option<Vec<&'a str>>,
    pub block: Option<&'a RawValue>,
    pub block_id: Option<&'a str>,
    pub block_ids: Option<Vec<&'a str>>,
    pub field: Option<&'a str>,
    pub offset: Option<usize>,
    pub text: Option<&'a RawValue>,
    pub content: Option<&'a RawValue>,
    pub target: Option<&'a str>,
    pub details: Option<&'a RawValue>,
}
pub(crate) fn operations(data: &[u8]) -> impl Iterator<Item = Event<'_>> {
    serde_json::from_slice::<Record<Event>>(data)
        .ok()
        .and_then(|r| r.batch)
        .into_iter()
        .flat_map(|b| b.operations)
        .filter(|e| e.subagent_tool_id.is_none())
}
impl<'a> Event<'a> {
    pub(crate) fn created(&self) -> Option<Message<'a>> {
        if self.kind != "message-create" {
            return None;
        }
        serde_json::from_str(self.message?.get()).ok()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Message<'a> {
    pub id: &'a str,
    pub role: &'a str,
    pub content: Option<&'a RawValue>,
    timestamp: Option<&'a RawValue>,
    metadata: Option<Source<'a>>,
    message_kind: Option<&'a RawValue>,
    async_question_reply: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Source<'a> {
    source: &'a str,
}

impl Message<'_> {
    pub(crate) fn ordinary(&self) -> bool {
        self.message_kind.is_none()
            && self.async_question_reply.is_none()
            && self.metadata.as_ref().is_none_or(|m| m.source == "desktop")
    }
    pub(crate) fn time(&self) -> Option<DateTime<Utc>> {
        serde_json::from_str(self.timestamp?.get()).ok()
    }
}
