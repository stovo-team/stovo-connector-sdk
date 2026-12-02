"""Tests for sidecar connector host features (extra_router, hot reload, env config)."""

from __future__ import annotations

from fastapi import APIRouter, Depends
from fastapi.testclient import TestClient

from examples.minimal_connector import DummyDocsConnector
from stovo_connector_sdk.server import create_multi_connector_app


class ExtraRouteConnector(DummyDocsConnector):
    kind = "extra"

    def extra_router(self, *, verify_auth=None, state_file=None):
        deps = [Depends(verify_auth)] if verify_auth else []
        router = APIRouter(dependencies=deps)

        @router.get("/connections")
        async def list_connections():
            return {"state_file": state_file, "connections": []}

        return router


def test_sidecar_extra_router_and_dynamic_reload() -> None:
    builtin = ExtraRouteConnector()
    runtime_loaded = False

    def loader():
        if not runtime_loaded:
            return {}
        plugin = DummyDocsConnector()
        plugin.kind = "plugin_notes"
        return {"plugin_notes": plugin}

    app = create_multi_connector_app(
        {"extra": builtin},
        auth_token="sidecar-secret",
        state_file="/data/state.json",
        connector_loader=loader,
    )
    client = TestClient(app)

    # Extra router enforces Bearer auth and receives state_file
    assert client.get("/connectors/extra/connections").status_code == 401
    resp = client.get(
        "/connectors/extra/connections",
        headers={"Authorization": "Bearer sidecar-secret"},
    )
    assert resp.status_code == 200
    assert resp.json() == {"state_file": "/data/state.json", "connections": []}

    # Hot-reload adds runtime connector without restarting sidecar
    runtime_loaded = True
    reload_resp = client.post(
        "/connectors/reload",
        headers={"Authorization": "Bearer sidecar-secret"},
    )
    assert reload_resp.status_code == 200
    body = reload_resp.json()
    assert body["added"] == ["plugin_notes"]
    assert "plugin_notes" in body["connectors"]

    scopes_resp = client.get(
        "/connectors/plugin_notes/scopes",
        headers={"Authorization": "Bearer sidecar-secret"},
    )
    assert scopes_resp.status_code == 200
    assert len(scopes_resp.json()["scopes"]) == 1
