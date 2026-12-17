import json
import tarfile
import zipfile

import numpy as np
import pytest

from meeting_eval.audio import SR, write_wav16k
from meeting_eval.datasets import (
    load_set, parse_ami_words, parse_fleurs_tsv, prepare_ami, prepare_fleurs, select_subset,
)
from meeting_eval.reference import Recording, Segment, save_recording

AMI_XML = b"""<?xml version="1.0" encoding="ISO-8859-1" standalone="yes"?>
<nite:root nite:id="ES2004a.A.words" xmlns:nite="http://nite.sourceforge.net/">
   <w nite:id="w0" starttime="0.37" endtime="0.95">Hmm</w>
   <w nite:id="w1" starttime="0.95" endtime="1.53">hmm</w>
   <w nite:id="w2" starttime="1.53" endtime="1.76">hmm</w>
   <w nite:id="w3" starttime="1.76" endtime="1.76" punc="true">.</w>
   <vocalsound nite:id="w4" starttime="5.0" endtime="5.1" type="cough"/>
   <w nite:id="w5" starttime="17.88" endtime="18.15">Yeah</w>
   <w nite:id="w6" starttime="63.81" endtime="64.2">Okay</w>
   <w nite:id="w7" starttime="64.2" endtime="66.04">Yep</w>
</nite:root>"""


def test_parse_fleurs_tsv_and_subset_is_deterministic():
    tsv = "1\ta.wav\tHalo.\thalo\n2\tb.wav\tApa kabar?\tapa kabar\n2\tb.wav\tApa kabar?\tapa kabar\n3\tc.wav\tBaik.\tbaik\n"
    rows = parse_fleurs_tsv(tsv)
    assert rows[0] == ("a.wav", "Halo.")
    first, second = select_subset(rows, 2, seed=13), select_subset(rows, 2, seed=13)
    assert first == second and len(first) == 2 and len({f for f, _ in first}) == 2


def test_prepare_fleurs_with_fake_fetch(tmp_path):
    src = tmp_path / "src"
    tsv = src / "test.tsv"
    src.mkdir()
    tsv.write_text("1\ta.wav\tHalo.\thalo\n2\tb.wav\tApa kabar?\tapa\n3\tc.wav\tBaik.\tbaik\n", encoding="utf-8")
    tar_path = src / "test.tar.gz"
    with tarfile.open(tar_path, "w:gz") as tar:
        for name in ("a.wav", "b.wav", "c.wav"):
            write_wav16k(src / name, np.zeros(SR // 2, dtype=np.float32))
            tar.add(src / name, arcname=f"test/{name}")

    def fetch(filename):
        return str(tsv if filename.endswith(".tsv") else tar_path)

    set_dir = prepare_fleurs("id", data_dir=tmp_path / "data", n=2, seed=1, fetch=fetch)
    rset = load_set("fleurs-id", tmp_path / "data")
    assert set_dir.name == "fleurs-id"
    assert len(rset.recordings) == 2
    rec = rset.recordings[0]
    assert rec.lang == "id" and rec.segments[0].end == 0.5
    assert json.loads((set_dir / "subset.json").read_text())["seed"] == 1
    assert prepare_fleurs("id", data_dir=tmp_path / "data", n=2, seed=1, fetch=None) == set_dir


def test_prepare_fleurs_counts_only_wanted_stems(tmp_path):
    src = tmp_path / "src"
    tsv = src / "test.tsv"
    src.mkdir()
    tsv.write_text("1\ta.wav\tHalo.\thalo\n2\tb.wav\tApa kabar?\tapa\n", encoding="utf-8")
    tar_path = src / "test.tar.gz"
    with tarfile.open(tar_path, "w:gz") as tar:
        write_wav16k(src / "a.wav", np.zeros(SR // 2, dtype=np.float32))
        tar.add(src / "a.wav", arcname="test/a.wav")

    data_dir = tmp_path / "data"
    (data_dir / "fleurs-id" / "_stray").mkdir(parents=True)

    def fetch(filename):
        return str(tsv if filename.endswith(".tsv") else tar_path)

    with pytest.raises(RuntimeError, match="expected 2 files, extracted 1"):
        prepare_fleurs("id", data_dir=data_dir, n=2, seed=1, fetch=fetch)


def test_parse_ami_words_groups_on_gaps_and_skips_punctuation():
    assert parse_ami_words(AMI_XML, "A") == [
        Segment("A", 0.37, 1.76, "Hmm hmm hmm", "en"),
        Segment("A", 17.88, 18.15, "Yeah", "en"),
        Segment("A", 63.81, 66.04, "Okay Yep", "en"),
    ]


def test_prepare_ami_with_fake_fetch(tmp_path):
    def fetch(url, dest):
        dest.parent.mkdir(parents=True, exist_ok=True)
        if url.endswith(".zip"):
            with zipfile.ZipFile(dest, "w") as zf:
                zf.writestr("words/ES2004a.A.words.xml", AMI_XML)
                zf.writestr("words/ES2004a.B.words.xml", AMI_XML.replace(b"Hmm", b"So"))
        elif url.endswith(".wav"):
            write_wav16k(dest, np.zeros(SR, dtype=np.float32))
        else:
            dest.write_text("SPEAKER ES2004a 1 0.37 1.39 <NA> <NA> MEO015 <NA> <NA>\n")

    prepare_ami(tmp_path / "data", meetings=("ES2004a",), fetch_url=fetch)
    rec = load_set("ami", tmp_path / "data").recordings[0]
    assert rec.id == "ES2004a" and rec.lang == "en"
    assert {s.speaker for s in rec.segments} == {"A", "B"}
    assert [s.start for s in rec.segments] == sorted(s.start for s in rec.segments)
    assert rec.num_speakers == 1


def test_load_set_mixes_dual_track_and_reads_glossary(tmp_path):
    rec_dir = tmp_path / "internal" / "rapat1"
    save_recording(Recording("rapat1", rec_dir, "mix", [Segment("Budi", 0.0, 1.0, "halo", "id")]))
    write_wav16k(rec_dir / "mic.wav", np.zeros(SR, dtype=np.float32))
    write_wav16k(rec_dir / "system.wav", np.zeros(SR, dtype=np.float32))
    (tmp_path / "internal" / "glossary.txt").write_text("Tauri\nSherpa, ONNX\n\n", encoding="utf-8")
    (tmp_path / "internal" / "_notes").mkdir()
    rset = load_set("internal", tmp_path)
    assert (rec_dir / "audio.wav").exists()
    assert [r.id for r in rset.recordings] == ["rapat1"]
    assert rset.glossary == ["Tauri", "Sherpa  ONNX"]
