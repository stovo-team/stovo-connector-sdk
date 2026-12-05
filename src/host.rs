use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, RwLock},
};

use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Method, Request, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::net::{TcpListener, UnixListener};
use url::form_urlencoded;

use crate::{
    AuthorizationRequest, CitationRequest, Connector, ConnectorError, SourceEvent, TextLocator,
};

#[derive(Clone)]
struct HostState {
    connectors: Arc<HashMap<String, Arc<dyn Connector>>>,
    remotes: Arc<RwLock<HashMap<String, String>>>,
    manifest: Option<PathBuf>,
    token: Option<Arc<[u8]>>,
    http: reqwest::Client,
}

/// Multi-connector HTTP/JSON host. Connector implementations are registered in-process;
/// runtime plugins should run as separate services and be registered by the deployment layer.
#[derive(Default)]
pub struct ConnectorHostBuilder {
    connectors: Vec<Arc<dyn Connector>>,
    remotes: HashMap<String, String>,
    manifest: Option<PathBuf>,
    token: Option<String>,
}
impl ConnectorHostBuilder {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }
    pub fn connector(mut self, connector: impl Connector) -> Self {
        self.connectors.push(Arc::new(connector));
        self
    }
    pub fn remote_connector(mut self, kind: impl Into<String>, url: impl Into<String>) -> Self {
        self.remotes.insert(kind.into(), url.into());
        self
    }
    pub fn remote_manifest(mut self, path: impl Into<PathBuf>) -> Self {
        self.manifest = Some(path.into());
        self
    }
    pub fn build(self) -> Result<ConnectorHost, ConnectorError> {
        let mut remotes = self.remotes;
        if let Some(path) = &self.manifest
            && path.exists()
        {
            let value: serde_json::Value = serde_json::from_slice(
                &std::fs::read(path).map_err(|e| ConnectorError::internal(e.to_string()))?,
            )
            .map_err(|e| ConnectorError::bad_request(e.to_string()))?;
            let declared = value
                .get("connectors")
                .and_then(serde_json::Value::as_object)
                .ok_or_else(|| {
                    ConnectorError::bad_request(
                        "connector manifest requires an object named connectors",
                    )
                })?;
            for (kind, url) in declared {
                let url = url.as_str().ok_or_else(|| {
                    ConnectorError::bad_request(format!("connector {kind} URL must be a string"))
                })?;
                remotes.insert(kind.clone(), url.to_owned());
            }
        }
        let mut connectors = HashMap::new();
        for connector in self.connectors {
            let kind = connector.kind().to_owned();
            if kind.is_empty() || connectors.insert(kind.clone(), connector).is_some() {
                return Err(ConnectorError::bad_request(format!(
                    "invalid or duplicate connector kind: {kind}"
                )));
            }
        }
        if connectors.is_empty() && remotes.is_empty() {
            return Err(ConnectorError::bad_request(
                "at least one connector is required",
            ));
        }
        for kind in connectors.keys() {
            if remotes.contains_key(kind) {
                return Err(ConnectorError::bad_request(format!(
                    "duplicate connector kind: {kind}"
                )));
            }
        }
        Ok(ConnectorHost {
            state: HostState {
                connectors: Arc::new(connectors),
                remotes: Arc::new(RwLock::new(remotes)),
                manifest: self.manifest,
                token: self.token.map(String::into_bytes).map(Arc::from),
                http: reqwest::Client::new(),
            },
        })
    }
}

#[derive(Clone)]
pub struct ConnectorHost {
    state: HostState,
}
impl ConnectorHost {
    pub fn builder() -> ConnectorHostBuilder {
        ConnectorHostBuilder::new()
    }
    pub fn router(&self) -> Router {
        Router::new()
            .route("/", any(dispatch))
            .route("/{*path}", any(dispatch))
            .with_state(self.state.clone())
    }
    pub async fn serve_tcp(self, listener: TcpListener) -> std::io::Result<()> {
        axum::serve(listener, self.router()).await
    }
    #[cfg(unix)]
    pub async fn serve_uds(self, listener: UnixListener) -> std::io::Result<()> {
        use hyper_util::rt::TokioExecutor;
        use hyper_util::rt::TokioIo;
        use hyper_util::server::conn::auto::Builder;
        use hyper_util::service::TowerToHyperService;
        let app = self.router();
        loop {
            let (stream, _) = listener.accept().await?;
            let io = TokioIo::new(stream);
            let svc = TowerToHyperService::new(app.clone());
            tokio::spawn(async move {
                let _ = Builder::new(TokioExecutor::new())
                    .serve_connection(io, svc)
                    .await;
            });
        }
    }
}

async fn dispatch(State(state): State<HostState>, request: Request<Body>) -> Response {
    let path = request.uri().path().trim_matches('/').to_owned();
    if path == "health" && request.method() == Method::GET {
        let mut kinds: Vec<_> = state.connectors.keys().cloned().collect();
        kinds.extend(
            state
                .remotes
                .read()
                .map(|r| r.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default(),
        );
        kinds.sort();
        return response(StatusCode::OK, json!({"status":"ok","connectors":kinds}));
    }
    if !authorized(&state, &request) {
        return response(
            StatusCode::UNAUTHORIZED,
            json!({"detail":"Missing or invalid Bearer authorization header"}),
        );
    }
    let method = request.method().clone();
    let query: HashMap<String, String> =
        form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
    if path == "connectors" && request.method() == Method::GET {
        let mut kinds: Vec<_> = state.connectors.keys().cloned().collect();
        kinds.extend(
            state
                .remotes
                .read()
                .map(|r| r.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default(),
        );
        kinds.sort();
        return response(StatusCode::OK, json!({"connectors":kinds}));
    }
    let remote_kinds: Vec<String> = state
        .remotes
        .read()
        .map(|r| r.keys().cloned().collect())
        .unwrap_or_default();
    if path == "connectors/reload" && request.method() == Method::POST {
        return match reload_remotes(&state).await {
            Ok(value) => response(StatusCode::OK, value),
            Err(error) => response(
                StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                json!({"detail":error.message}),
            ),
        };
    }
    let parts: Vec<&str> = path.split('/').collect();
    let (kind, endpoint) = if parts.first() == Some(&"connectors") && parts.len() >= 3 {
        (parts[1].to_owned(), parts[2..].join("/"))
    } else {
        let kind = request
            .headers()
            .get("x-connector-kind")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .or_else(|| query.get("connector").cloned());
        match kind {
            Some(k) => (k, path.clone()),
            None if state.connectors.len() + remote_kinds.len() == 1 => (
                state
                    .connectors
                    .keys()
                    .chain(remote_kinds.iter())
                    .next()
                    .cloned()
                    .unwrap_or_default(),
                path.clone(),
            ),
            _ => {
                return response(
                    StatusCode::BAD_REQUEST,
                    json!({"detail":"X-Connector-Kind header is required when multiple connectors are hosted"}),
                );
            }
        }
    };
    let Some(connector) = state.connectors.get(&kind) else {
        if let Some(base) = state
            .remotes
            .read()
            .ok()
            .and_then(|r| r.get(&kind).cloned())
        {
            return proxy_remote(&state, &base, &endpoint, &query, request).await;
        }
        return response(
            StatusCode::NOT_FOUND,
            json!({"detail":format!("Connector '{kind}' not found on this host")}),
        );
    };
    if endpoint == "health" && method == Method::GET {
        return response(StatusCode::OK, json!({"status":"ok"}));
    }
    if endpoint.starts_with("connections") {
        let query_string = request.uri().query().unwrap_or_default().to_owned();
        let body = if method == Method::POST {
            match read_json(request).await {
                Ok(value) => value,
                Err(error) => {
                    return response(StatusCode::BAD_REQUEST, json!({"detail":error.message}));
                }
            }
        } else {
            Value::Null
        };
        return match connector
            .extension(method.as_str(), &endpoint, &query_string, body)
            .await
        {
            Ok(value) => response(StatusCode::OK, value),
            Err(error) => response(
                StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                json!({"detail":error.message}),
            ),
        };
    }
    let tenant = request
        .headers()
        .get("x-tenant-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let connection = request
        .headers()
        .get("x-connection-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let query_string = request.uri().query().unwrap_or_default().to_owned();
    let result: Result<Value, ConnectorError> = match (method.clone(), endpoint.as_str()) {
        (Method::GET, "scopes") => connector.scopes().await.map(|scopes| json!({"scopes":scopes.into_iter().map(|mut s| { if s.principal_id.is_none() { s.principal_id=connector.principal_for(&s.tenant_id,&s.connection_id); } s }).collect::<Vec<_>>()})),
        (Method::GET, "backfill/begin") => match (tenant.as_deref(), connection.as_deref()) { (Some(t), Some(c)) => connector.begin_backfill(t,c,number(&query,"page_size",100,1,1000)).await.and_then(as_json), _ => Err(ConnectorError::bad_request("X-Tenant-ID and X-Connection-ID headers are required for backfill")) },
        (Method::GET, "backfill/continue") => match query.get("cursor") { Some(cursor) => connector.continue_backfill(cursor,number(&query,"page_size",100,1,1000),query.get("backfill_id").map(String::as_str),tenant.as_deref(),connection.as_deref()).await.and_then(as_json), None => Err(ConnectorError::bad_request("cursor query parameter is required")) },
        (Method::GET, "events") => match query.get("cursor") { Some(cursor) => connector.events(cursor,number(&query,"limit",100,1,1000),tenant.as_deref(),connection.as_deref()).await.and_then(as_json), None => Err(ConnectorError::bad_request("cursor query parameter is required")) },
        (Method::GET, "changes") => match (tenant.as_deref(),connection.as_deref()) { (Some(t),Some(c)) => connector.changes(t,c,query.get("after_sequence").and_then(|v|v.parse().ok()).unwrap_or(0),number(&query,"limit",100,1,1000)).await.and_then(|events: Vec<SourceEvent>| serde_json::to_value(json!({"events":events})).map_err(|e|ConnectorError::internal(e.to_string()))), _ => Err(ConnectorError::bad_request("X-Tenant-ID and X-Connection-ID headers are required for list_changes")) },
        (Method::GET, _) if endpoint.starts_with("resources/") && endpoint.ends_with("/snapshot") => {
            let resource = endpoint.trim_start_matches("resources/").trim_end_matches("/snapshot").trim_end_matches('/');
            match query.get("revision_id") { Some(revision) => connector.snapshot(resource,revision,tenant.as_deref(),connection.as_deref()).await.and_then(as_json), None => Err(ConnectorError::bad_request("revision_id query parameter is required")) }
        },
        (Method::POST, "authorization:check") => match read_json(request).await {
            Ok(body) => match serde_json::from_value::<AuthorizationRequest>(body) { Ok(input) => connector.authorize(&input.principal_id,input.operation,&input.resource_ids,tenant.as_deref(),connection.as_deref()).await.and_then(|decisions| serde_json::to_value(json!({"decisions":decisions})).map_err(|e|ConnectorError::internal(e.to_string()))), Err(e) => Err(ConnectorError::bad_request(e.to_string())) }, Err(e) => Err(e),
        },
        (Method::POST, "citations:resolve") => match read_json(request).await { Ok(body) => match serde_json::from_value::<CitationRequest>(body) { Ok(input) => connector.resolve_citation(&input.resource_id,&input.revision_id,TextLocator{start:input.start,end:input.end},tenant.as_deref(),connection.as_deref()).await.and_then(as_json), Err(e) => Err(ConnectorError::bad_request(e.to_string())) }, Err(e) => Err(e) },
        _ => {
            let body = if method == Method::POST { match read_json(request).await { Ok(value) => value, Err(error) => return response(StatusCode::BAD_REQUEST,json!({"detail":error.message})) } } else { Value::Null };
            connector.extension(method.as_str(), &endpoint, &query_string, body).await
        },
    };
    match result {
        Ok(value) => response(StatusCode::OK, value),
        Err(err) => response(
            StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            json!({"detail":err.message}),
        ),
    }
}

async fn reload_remotes(state: &HostState) -> Result<Value, ConnectorError> {
    let Some(path) = &state.manifest else {
        return Err(ConnectorError::bad_request(
            "connector reload is not configured",
        ));
    };
    let value: Value = serde_json::from_slice(
        &std::fs::read(path).map_err(|e| ConnectorError::internal(e.to_string()))?,
    )
    .map_err(|e| ConnectorError::bad_request(e.to_string()))?;
    let declared = value
        .get("connectors")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            ConnectorError::bad_request("connector manifest requires an object named connectors")
        })?;
    let mut remotes = HashMap::new();
    for (kind, url) in declared {
        if state.connectors.contains_key(kind) {
            continue;
        }
        let url = url.as_str().ok_or_else(|| {
            ConnectorError::bad_request(format!("connector {kind} URL must be a string"))
        })?;
        remotes.insert(kind.clone(), url.to_owned());
    }
    let mut current = state
        .remotes
        .write()
        .map_err(|_| ConnectorError::internal("connector registry lock poisoned"))?;
    let added: Vec<_> = remotes
        .keys()
        .filter(|k| !current.contains_key(*k))
        .cloned()
        .collect();
    *current = remotes;
    let mut kinds: Vec<_> = state
        .connectors
        .keys()
        .chain(current.keys())
        .cloned()
        .collect();
    kinds.sort();
    Ok(json!({"status":"reloaded","connectors":kinds,"added":added}))
}

async fn proxy_remote(
    state: &HostState,
    base: &str,
    endpoint: &str,
    query: &HashMap<String, String>,
    request: Request<Body>,
) -> Response {
    let suffix = if query.is_empty() {
        String::new()
    } else {
        format!(
            "?{}",
            form_urlencoded::Serializer::new(String::new())
                .extend_pairs(query)
                .finish()
        )
    };
    let target = format!(
        "{}/{}{}",
        base.trim_end_matches('/'),
        endpoint.trim_start_matches('/'),
        suffix
    );
    let mut builder = state.http.request(request.method().clone(), target);
    for name in [
        "authorization",
        "x-tenant-id",
        "x-connection-id",
        "x-connector-kind",
    ] {
        if let Some(value) = request.headers().get(name) {
            builder = builder.header(name, value);
        }
    }
    let body = match to_bytes(request.into_body(), 2 * 1024 * 1024).await {
        Ok(value) => value,
        Err(error) => {
            return response(
                StatusCode::BAD_REQUEST,
                json!({"detail": error.to_string()}),
            );
        }
    };
    let result = match builder.body(body).send().await {
        Ok(value) => value,
        Err(error) => {
            return response(
                StatusCode::BAD_GATEWAY,
                json!({"detail": format!("connector service unavailable: {error}")}),
            );
        }
    };
    let status = StatusCode::from_u16(result.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let bytes = match result.bytes().await {
        Ok(value) => value,
        Err(error) => {
            return response(
                StatusCode::BAD_GATEWAY,
                json!({"detail": error.to_string()}),
            );
        }
    };
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(bytes))
        .unwrap_or_else(|_| {
            response(
                StatusCode::BAD_GATEWAY,
                json!({"detail":"invalid connector response"}),
            )
        })
}

fn authorized(state: &HostState, request: &Request<Body>) -> bool {
    let Some(expected) = &state.token else {
        return true;
    };
    let Some(value) = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    expected.as_ref().ct_eq(value.as_bytes()).into()
}
fn number(query: &HashMap<String, String>, key: &str, default: u32, min: u32, max: u32) -> u32 {
    query
        .get(key)
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(default)
        .clamp(min, max)
}
async fn read_json(request: Request<Body>) -> Result<Value, ConnectorError> {
    let bytes = to_bytes(request.into_body(), 2 * 1024 * 1024)
        .await
        .map_err(|e| ConnectorError::bad_request(e.to_string()))?;
    serde_json::from_slice(&bytes).map_err(|e| ConnectorError::bad_request(e.to_string()))
}
fn as_json<T: serde::Serialize>(value: T) -> Result<Value, ConnectorError> {
    serde_json::to_value(value).map_err(|e| ConnectorError::internal(e.to_string()))
}
fn response(status: StatusCode, value: Value) -> Response {
    (status, Json(value)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AuthorizationDecision, AuthorizationOperation, BackfillResponse, CitationResolution,
        EventsResponse, ResourceSnapshot, ScopeItem,
    };
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    struct Fixture;
    #[async_trait::async_trait]
    impl Connector for Fixture {
        fn kind(&self) -> &'static str {
            "fixture"
        }
        async fn scopes(&self) -> Result<Vec<ScopeItem>, ConnectorError> {
            Ok(vec![ScopeItem {
                tenant_id: "tenant-a".into(),
                connection_id: "conn-a".into(),
                principal_id: Some("principal-a".into()),
            }])
        }
        async fn begin_backfill(
            &self,
            _: &str,
            _: &str,
            _: u32,
        ) -> Result<BackfillResponse, ConnectorError> {
            Ok(BackfillResponse {
                snapshots: vec![],
                cursor: None,
                fence_cursor: None,
                scope_reset: false,
                backfill_id: None,
            })
        }
        async fn continue_backfill(
            &self,
            _: &str,
            _: u32,
            _: Option<&str>,
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<BackfillResponse, ConnectorError> {
            Err(ConnectorError::internal("unused"))
        }
        async fn events(
            &self,
            _: &str,
            _: u32,
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<EventsResponse, ConnectorError> {
            Ok(EventsResponse {
                events: vec![],
                cursor: "next".into(),
                has_more: false,
            })
        }
        async fn changes(
            &self,
            _: &str,
            _: &str,
            _: i64,
            _: u32,
        ) -> Result<Vec<SourceEvent>, ConnectorError> {
            Ok(vec![])
        }
        async fn snapshot(
            &self,
            _: &str,
            _: &str,
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<ResourceSnapshot, ConnectorError> {
            Err(ConnectorError::not_found("missing"))
        }
        async fn authorize(
            &self,
            _: &str,
            _: AuthorizationOperation,
            _: &[String],
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<Vec<AuthorizationDecision>, ConnectorError> {
            Ok(vec![])
        }
        async fn resolve_citation(
            &self,
            r: &str,
            v: &str,
            _: TextLocator,
            _: Option<&str>,
            _: Option<&str>,
        ) -> Result<CitationResolution, ConnectorError> {
            Ok(CitationResolution {
                resource_id: r.into(),
                revision_id: v.into(),
                url: "https://example.test".into(),
                title: String::new(),
                snippet: String::new(),
            })
        }
    }

    #[tokio::test]
    async fn protocol_routes_and_auth_match_python_host_contract() {
        let app = ConnectorHost::builder()
            .token("secret")
            .connector(Fixture)
            .build()
            .unwrap()
            .router();
        let health = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(health.status(), StatusCode::OK);
        let unauthorized = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/connectors/fixture/scopes")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);
        let response = app
            .oneshot(
                Request::builder()
                    .uri("/connectors/fixture/events?cursor=start")
                    .header("authorization", "Bearer secret")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"events":[],"cursor":"next","has_more":false})
        );
    }
}
