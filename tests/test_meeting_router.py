from fastapi.testclient import TestClient
from backend.app.main import app

client = TestClient(app)

def test_export_markdown():
    res = client.post("/api/meeting/export/markdown", json={
        "title": "Uji Rapat",
        "transcript": [{"speaker": "Budi", "transcript": "Halo semuanya"}],
        "annotations": {"executive_summary": "Uji ringkasan"}
    })
    assert res.status_code == 200
    assert "Uji Rapat" in res.text

def test_export_json():
    res = client.post("/api/meeting/export/json", json={
        "title": "Uji Rapat",
        "transcript": [{"speaker": "Budi", "transcript": "Halo semuanya"}],
        "annotations": {"executive_summary": "Uji ringkasan"}
    })
    assert res.status_code == 200
    data = res.json()
    assert data["title"] == "Uji Rapat"
