use chrono::Utc;
use serde_json::{Value, json};
use stovo_connector_sdk::{BackfillResponse, SourceEvent, SourceEventKind};

#[test]
fn source_event_json_matches_v1_contract() {
    let event = SourceEvent {
        schema_version: "v1".into(),
        event_id: "evt-1".into(),
        tenant_id: "tenant-a".into(),
        connection_id: "conn-a".into(),
        resource_id: "doc-a".into(),
        revision_id: "r2".into(),
        order_token: "2".into(),
        source_sequence: 2,
        container_id: "folder-a".into(),
        observed_at: Utc::now(),
        kind: SourceEventKind::Update,
        policy_refs: vec!["readers".into()],
        tombstone: Some(false),
    };
    let value = serde_json::to_value(event).unwrap();
    assert_eq!(value["schema_version"], "v1");
    assert_eq!(value["kind"], "update");
    assert_eq!(value["source_sequence"], 2);
    assert_eq!(value["tombstone"], false);
}

#[test]
fn backfill_contract_omits_optional_null_fields() {
    let response = BackfillResponse {
        snapshots: vec![],
        cursor: None,
        fence_cursor: None,
        scope_reset: false,
        backfill_id: None,
    };
    let value: Value = serde_json::to_value(response).unwrap();
    assert_eq!(value, json!({"snapshots": [], "scope_reset": false}));
}
