import json
import subprocess

import httpx
import pytest

import meeting_eval.notes as notes_mod
from meeting_eval.notes import (
    MODELS, OPENAI_BASE_URL, OPENROUTER_BASE_URL, blind, found, invented_assignees,
    parse_usage, prices, recall, run,
)

NOTES = {
    "lang": "id",
    "summary": "S",
    "decisions": ["Paket Hemat diluncurkan 1 November.", "Laporan pakai Looker."],
    "action_items": [
        {"task": "Kirim deck harga ke CV Sinar Abadi", "assignee": "Budi", "due": "Jumat"},
        {"task": "Cek stok Surabaya", "assignee": "Pak Joko", "due": None},
        {"task": "Perpanjang SSL", "assignee": None, "due": None},
    ],
    "topics": [],
}
EXPECTED = {
    "decisions": [
        {"id": "d1", "keywords": ["paket hemat", "november"]},
        {"id": "d2", "keywords": ["tokopedia ads"]},
        {"id": "d3", "keywords": ["looker"]},
    ],
    "action_items": [
        {"id": "a1", "keywords": ["deck", "sinar"], "assignee": "Budi"},
        {"id": "a2", "keywords": ["maju jaya"], "assignee": "Sari"},
    ],
}
TRANSCRIPT = {"segments": [
    {"speaker": "Budi", "start": 0.0, "end": 1.0, "text": "Saya kirim deck ke Sinar."},
    {"speaker": "Rina", "start": 1.0, "end": 2.0, "text": "Dimas, stok Surabaya ya."},
]}


def test_found_needs_every_keyword_after_normalization():
    assert found(["paket hemat", "november"], "Paket Hemat diluncurkan 1 November.")
    assert not found(["paket hemat", "desember"], "Paket Hemat diluncurkan 1 November.")
    assert found(["2.3"], "Rilis v2.3 mundur")


def test_recall_matches_items_within_one_entry():
    assert recall(NOTES, EXPECTED) == {"decisions": (2, 3), "actions": (1, 2)}


def test_recall_does_not_join_keywords_across_entries():
    notes = {**NOTES, "decisions": ["Paket Hemat", "mulai November"]}
    assert recall(notes, EXPECTED)["decisions"] == (0, 3)


def test_invented_owners_are_names_not_in_the_transcript():
    assert invented_assignees(NOTES, TRANSCRIPT) == ["Pak Joko"]


def test_parse_usage_reads_the_cli_line():
    openrouter_stderr = (
        "OpenRouter usage: 1200 prompt + 300 completion tokens (openrouter:x/y) in 12.5 s\n"
        "wrote a and b\n"
    )
    api_stderr = (
        "API usage: 850 prompt + 150 completion tokens (openai:gpt-6-luna) in 4.2 s\n"
        "wrote a and b\n"
    )
    assert parse_usage(openrouter_stderr) == (1200, 300, 12.5)
    assert parse_usage(api_stderr) == (850, 150, 4.2)


def test_models_match_rust_notes_allowlist():
    assert MODELS == (
        "gpt-6-luna",
        "gpt-5.6-luna",
        "deepseek/deepseek-v3.2",
        "google/gemma-4-31b-it",
    )


def test_prices_raises_on_http_error(monkeypatch):
    req = httpx.Request("GET", "https://openrouter.ai/api/v1/models")
    monkeypatch.setattr(notes_mod.httpx, "get", lambda *a, **kw: httpx.Response(503, request=req))
    with pytest.raises(httpx.HTTPStatusError):
        prices(("deepseek/deepseek-v3.2",))


def test_run_passes_provider_base_url_for_openrouter_and_openai_models(tmp_path, monkeypatch):
    seen_cmds = []

    def fake_run(cmd, capture_output=True, text=True):
        seen_cmds.append(cmd)
        out_dir = tmp_path / "out"
        (out_dir / "t.notes.json").write_text(json.dumps(NOTES), encoding="utf-8")
        return subprocess.CompletedProcess(
            cmd, 0, stdout="",
            stderr="API usage: 100 prompt + 20 completion tokens (provider:m) in 1.0 s\n",
        )

    monkeypatch.setattr(notes_mod.subprocess, "run", fake_run)
    transcript = tmp_path / "t.json"
    transcript.write_text("{}", encoding="utf-8")

    run(tmp_path / "annotator", transcript, "deepseek/deepseek-v3.2", "id", tmp_path / "out")
    run(tmp_path / "annotator", transcript, "gpt-6-luna", "id", tmp_path / "out")

    assert seen_cmds[0][seen_cmds[0].index("--base-url") + 1] == OPENROUTER_BASE_URL
    assert seen_cmds[1][seen_cmds[1].index("--base-url") + 1] == OPENAI_BASE_URL


def test_blind_labels_are_shuffled_per_transcript_and_mapped_back():
    results = {
        ("t1", "id"): {"m1": NOTES, "m2": NOTES},
        ("t2", "id"): {"m1": NOTES, "m2": NOTES},
    }
    page, mapping = blind(results, seed=1)
    assert set(mapping) == {"t1/id", "t2/id"}
    for labels in mapping.values():
        assert sorted(labels) == ["A", "B"] and sorted(labels.values()) == ["m1", "m2"]
    assert "## t1 (id)" in page and "### A" in page and "m1" not in page
