use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SourceEventKind {
    #[default]
    Create,
    Update,
    Delete,
    AclChange,
    Move,
    Restore,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AuthorizationOperation {
    Read,
    Ingest,
    ModelTransfer,
    Export,
    Codex,
    Reply,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScopeItem {
    pub tenant_id: String,
    pub connection_id: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub principal_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ResourceSnapshot {
    pub tenant_id: String,
    pub connection_id: String,
    pub resource_id: String,
    pub revision_id: String,
    pub content_revision_id: String,
    pub metadata_revision_id: String,
    pub observed_at: DateTime<Utc>,
    pub content: String,
    #[serde(default)]
    pub metadata: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SourceEvent {
    #[serde(default = "schema_v1")]
    pub schema_version: String,
    pub event_id: String,
    pub tenant_id: String,
    pub connection_id: String,
    pub resource_id: String,
    pub revision_id: String,
    pub order_token: String,
    pub source_sequence: i64,
    pub container_id: String,
    pub observed_at: DateTime<Utc>,
    #[serde(default)]
    pub kind: SourceEventKind,
    #[serde(default)]
    pub policy_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tombstone: Option<bool>,
}
fn schema_v1() -> String {
    "v1".into()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct BackfillResponse {
    #[serde(default)]
    pub snapshots: Vec<ResourceSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fence_cursor: Option<String>,
    #[serde(default)]
    pub scope_reset: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backfill_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct EventsResponse {
    pub events: Vec<SourceEvent>,
    pub cursor: String,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthorizationDecision {
    pub resource_id: String,
    pub allowed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default = "revision_one")]
    pub policy_revision: String,
}
fn revision_one() -> String {
    "1".into()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct TextLocator {
    pub start: u64,
    pub end: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CitationResolution {
    pub resource_id: String,
    pub revision_id: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub snippet: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthorizationRequest {
    pub schema_version: String,
    pub principal_id: String,
    pub operation: AuthorizationOperation,
    pub resource_ids: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AuthorizationResponse {
    pub decisions: Vec<AuthorizationDecision>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CitationRequest {
    pub resource_id: String,
    pub revision_id: String,
    pub start: u64,
    pub end: u64,
}
