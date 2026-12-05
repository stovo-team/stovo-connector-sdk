use chrono::Utc;
use serde_json::json;
use stovo_connector_sdk::async_trait;
use stovo_connector_sdk::{
    AuthorizationDecision, AuthorizationOperation, BackfillResponse, CitationResolution, Connector,
    ConnectorError, ConnectorHost, EventsResponse, ResourceSnapshot, ScopeItem, SourceEvent,
    TextLocator,
};
use tokio::net::TcpListener;

struct MinimalConnector;

#[async_trait]
impl Connector for MinimalConnector {
    fn kind(&self) -> &'static str {
        "minimal"
    }
    async fn scopes(&self) -> Result<Vec<ScopeItem>, ConnectorError> {
        Ok(vec![ScopeItem {
            tenant_id: "tenant-demo".into(),
            connection_id: "connection-demo".into(),
            principal_id: Some("principal-demo".into()),
        }])
    }
    async fn begin_backfill(
        &self,
        tenant: &str,
        connection: &str,
        _page_size: u32,
    ) -> Result<BackfillResponse, ConnectorError> {
        Ok(BackfillResponse {
            snapshots: vec![ResourceSnapshot {
                tenant_id: tenant.into(),
                connection_id: connection.into(),
                resource_id: "doc-1".into(),
                revision_id: "1".into(),
                content_revision_id: "1".into(),
                metadata_revision_id: "1".into(),
                observed_at: Utc::now(),
                content: "Example connector document".into(),
                metadata: json!({"title":"Example"}),
            }],
            cursor: None,
            fence_cursor: Some("demo-fence".into()),
            scope_reset: true,
            backfill_id: None,
        })
    }
    async fn continue_backfill(
        &self,
        _cursor: &str,
        _page_size: u32,
        _backfill_id: Option<&str>,
        _tenant: Option<&str>,
        _connection: Option<&str>,
    ) -> Result<BackfillResponse, ConnectorError> {
        Ok(BackfillResponse {
            snapshots: vec![],
            cursor: None,
            fence_cursor: None,
            scope_reset: false,
            backfill_id: None,
        })
    }
    async fn events(
        &self,
        _cursor: &str,
        _limit: u32,
        _tenant: Option<&str>,
        _connection: Option<&str>,
    ) -> Result<EventsResponse, ConnectorError> {
        Ok(EventsResponse {
            events: vec![],
            cursor: "demo-cursor".into(),
            has_more: false,
        })
    }
    async fn changes(
        &self,
        _tenant: &str,
        _connection: &str,
        _after_sequence: i64,
        _limit: u32,
    ) -> Result<Vec<SourceEvent>, ConnectorError> {
        Ok(vec![])
    }
    async fn snapshot(
        &self,
        _resource: &str,
        _revision: &str,
        _tenant: Option<&str>,
        _connection: Option<&str>,
    ) -> Result<ResourceSnapshot, ConnectorError> {
        Err(ConnectorError::not_found("resource not found"))
    }
    async fn authorize(
        &self,
        principal: &str,
        _operation: AuthorizationOperation,
        ids: &[String],
        _tenant: Option<&str>,
        _connection: Option<&str>,
    ) -> Result<Vec<AuthorizationDecision>, ConnectorError> {
        Ok(ids
            .iter()
            .map(|id| AuthorizationDecision {
                resource_id: id.clone(),
                allowed: principal == "principal-demo",
                reason: None,
                policy_revision: "1".into(),
            })
            .collect())
    }
    async fn resolve_citation(
        &self,
        resource: &str,
        revision: &str,
        locator: TextLocator,
        _tenant: Option<&str>,
        _connection: Option<&str>,
    ) -> Result<CitationResolution, ConnectorError> {
        Ok(CitationResolution {
            resource_id: resource.into(),
            revision_id: revision.into(),
            url: format!(
                "https://example.test/doc/{resource}?start={}",
                locator.start
            ),
            title: "Example".into(),
            snippet: String::new(),
        })
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = std::env::var("CONNECTOR_AUTH_TOKEN").ok();
    let mut builder = ConnectorHost::builder().connector(MinimalConnector);
    if let Some(token) = token {
        builder = builder.token(token)
    }
    let listener = TcpListener::bind("0.0.0.0:8080").await?;
    builder.build()?.serve_tcp(listener).await?;
    Ok(())
}
