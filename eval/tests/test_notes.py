from meeting_eval.notes import blind, found, invented_assignees, parse_usage, recall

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
    stderr = "OpenRouter usage: 1200 prompt + 300 completion tokens (openrouter:x/y) in 12.5 s\nwrote a and b\n"
    assert parse_usage(stderr) == (1200, 300, 12.5)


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
