use async_trait::async_trait;
use std::{error::Error, fmt};

use crate::{
    AuthorizationDecision, AuthorizationOperation, BackfillResponse, CitationResolution,
    EventsResponse, ResourceSnapshot, ScopeItem, SourceEvent, TextLocator,
};

#[derive(Debug)]
pub struct ConnectorError {
    pub status: u16,
    pub message: String,
}
impl ConnectorError {
    pub fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: 400,
            message: message.into(),
        }
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: 404,
            message: message.into(),
        }
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            status: 500,
            message: message.into(),
        }
    }
}
impl fmt::Display for ConnectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl Error for ConnectorError {}

#[async_trait]
pub trait Connector: Send + Sync + 'static {
    fn kind(&self) -> &'static str;
    async fn scopes(&self) -> Result<Vec<ScopeItem>, ConnectorError>;
    async fn begin_backfill(
        &self,
        tenant_id: &str,
        connection_id: &str,
        page_size: u32,
    ) -> Result<BackfillResponse, ConnectorError>;
    async fn continue_backfill(
        &self,
        cursor: &str,
        page_size: u32,
        backfill_id: Option<&str>,
        tenant_id: Option<&str>,
        connection_id: Option<&str>,
    ) -> Result<BackfillResponse, ConnectorError>;
    async fn events(
        &self,
        cursor: &str,
        limit: u32,
        tenant_id: Option<&str>,
        connection_id: Option<&str>,
    ) -> Result<EventsResponse, ConnectorError>;
    async fn changes(
        &self,
        tenant_id: &str,
        connection_id: &str,
        after_sequence: i64,
        limit: u32,
    ) -> Result<Vec<SourceEvent>, ConnectorError>;
    async fn snapshot(
        &self,
        resource_id: &str,
        revision_id: &str,
        tenant_id: Option<&str>,
        connection_id: Option<&str>,
    ) -> Result<ResourceSnapshot, ConnectorError>;
    async fn authorize(
        &self,
        principal_id: &str,
        operation: AuthorizationOperation,
        resource_ids: &[String],
        tenant_id: Option<&str>,
        connection_id: Option<&str>,
    ) -> Result<Vec<AuthorizationDecision>, ConnectorError>;
    async fn resolve_citation(
        &self,
        resource_id: &str,
        revision_id: &str,
        locator: TextLocator,
        tenant_id: Option<&str>,
        connection_id: Option<&str>,
    ) -> Result<CitationResolution, ConnectorError>;
    fn principal_for(&self, _tenant_id: &str, _connection_id: &str) -> Option<String> {
        None
    }
    async fn extension(
        &self,
        _method: &str,
        _path: &str,
        _query: &str,
        _body: serde_json::Value,
    ) -> Result<serde_json::Value, ConnectorError> {
        Err(ConnectorError::not_found("Not Found"))
    }
}
