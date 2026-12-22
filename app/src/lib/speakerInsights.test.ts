import assert from "node:assert/strict";
import test from "node:test";
import type { Segment, Speaker } from "../api";
import { computeSpeakerAnalytics, detectSpeakerNameHints } from "./speakerInsights.ts";
import { lanes } from "./timeline.ts";

const unnamed: Speaker[] = [
  { label: "spk0", name: "Speaker 1" },
  { label: "SPEAKER_02", name: "SPEAKER_02" },
];
const facilitator = { label: "spk3", name: "Nadia" };
const [first, second] = unnamed;

function segment(speaker: Speaker, text: string, start = 0, end = start + 4): Segment {
  return { speaker: speaker.label, text, start, end };
}

test("analytics preserve lane order, clamp durations, and match the lane shares", () => {
  const speakers = [second, first, facilitator];
  const segments = [
    segment(first, " one\ttwo  three ", 0, 4),
    segment(first, "four", 6, 9),
    segment(first, "five", 11.01, 13.01),
    segment(second, "a\nb", 14, 26),
    segment(first, "six", 26, 29),
    segment(first, "", 30, 28),
  ];
  const result = computeSpeakerAnalytics(speakers, segments);
  assert.deepEqual(result, {
    totalTalkSeconds: 24,
    speakers: [
      { ...second, index: 0, talkSeconds: 12, sharePct: 50, turnCount: 1, longestMonologueSeconds: 12, wordCount: 2, wordsPerMinute: 10 },
      { ...first, index: 1, talkSeconds: 12, sharePct: 50, turnCount: 2, longestMonologueSeconds: 7, wordCount: 6, wordsPerMinute: 30 },
      { ...facilitator, index: 2, talkSeconds: 0, sharePct: 0, turnCount: 0, longestMonologueSeconds: 0, wordCount: 0, wordsPerMinute: null },
    ],
  });
  assert.deepEqual(result.speakers.map((speaker) => speaker.sharePct),
    lanes(segments, speakers.map((speaker) => speaker.label), 30).map((lane) => lane.share));
});

test("another speaker breaks a monologue even when consecutive clips touch", () => {
  const result = computeSpeakerAnalytics(unnamed, [
    segment(first, "", 0, 5), segment(second, "", 5, 6), segment(first, "", 6, 11),
  ]);
  assert.equal(result.speakers[0].longestMonologueSeconds, 5);
  assert.equal(result.speakers[0].turnCount, 2);
});

test("rounded pace requires at least ten seconds and one word", () => {
  const metrics = (seconds: number, text: string) => computeSpeakerAnalytics([first], [segment(first, text, 0, seconds)]).speakers[0];
  assert.equal(metrics(9.99, "word").wordsPerMinute, null);
  assert.equal(metrics(10, "word").wordsPerMinute, 6);
  assert.equal(metrics(17, "two words").wordsPerMinute, 7);
  assert.equal(metrics(20, "  \n").wordsPerMinute, null);
  assert.equal(metrics(0, "word").sharePct, 0);
  assert.deepEqual(computeSpeakerAnalytics([], []), { speakers: [], totalTalkSeconds: 0 });
});

test("shares use all spoken time, even for labels outside the supplied lanes", () => {
  const { speakers, totalTalkSeconds } = computeSpeakerAnalytics([first], [
    segment(first, "", 0, 2), segment(second, "", 1, 5),
  ]);
  assert.equal(totalTalkSeconds, 6);
  assert.equal(speakers[0].sharePct, 33);
});

test("Indonesian introductions extract up to two words and strip honorifics", () => {
  const cases = [
    ["Nama saya Rina Putri. Selamat datang!", "Rina Putri"],
    ["Perkenalkan, saya Pak Budi.", "Budi"],
    ["Halo saya Rina. Kita mulai.", "Rina"],
    ["Selamat sore, saya Mbak Ayu dari tim riset.", "Ayu"],
    ["Saya Joko dari Surabaya.", "Joko"],
    ["Ini Bang Dimas dari tim data.", "Dimas"],
    ["Saya Tari.", "Tari"],
  ];
  for (const [text, suggestedName] of cases) {
    assert.deepEqual(detectSpeakerNameHints(unnamed, [segment(first, text, 14)]), [{
      label: first.label, currentName: first.name, suggestedName, confidence: "high",
      quote: text, segmentIndex: 0, start: 14,
    }], text);
  }
});

test("English introductions accept contractions, Unicode names, and common greetings", () => {
  const cases = [
    ["My name is Léa Chen.", "Léa Chen"],
    ["This is Alice from support.", "Alice"],
    ["Hi, I’m Joseph.", "Joseph"],
    ["Hello I am Maria Li from the agency.", "Maria Li"],
    ["Hey, this is Nia.", "Nia"],
    ["I am Peter from London.", "Peter"],
    ["I'm Sita, and here's the update.", "Sita"],
  ];
  for (const [text, name] of cases) {
    assert.equal(detectSpeakerNameHints(unnamed, [segment(second, text)])[0]?.suggestedName, name, text);
  }
});

test("handoffs point to the address segment and can skip one continuation by the same speaker", () => {
  const cases = [
    ["Silakan Mas Budi.", "Budi"],
    ["Lanjut, Mbak Ayu.", "Ayu"],
    ["Gimana, Bu Sari?", "Sari"],
    ["Menurut Pak Budi, bagaimana?", "Budi"],
    ["Tolong Kak Lia jawab dulu.", "Lia"],
    ["Makasih Bang Dimas.", "Dimas"],
    ["Terima kasih Ibu Rina Putri.", "Rina Putri"],
    ["Pak Budi, bagaimana soal ini?", "Budi"],
    ["Bisa lanjut, Mas Budi?", "Budi"],
    ["Go ahead, Maria.", "Maria"],
    ["Over to you, Rina.", "Rina"],
    ["What do you think, Joko?", "Joko"],
    ["Thanks, Léa.", "Léa"],
    ["Maria Li, can you take this?", "Maria Li"],
    ["Rina, could you give us an update?", "Rina"],
  ];
  for (const [text, suggestedName] of cases) {
    assert.deepEqual(detectSpeakerNameHints([...unnamed, facilitator], [
      segment(facilitator, text, 8), segment(facilitator, "For next week.", 12), segment(second, "Okay.", 16),
    ]), [{
      label: second.label, currentName: second.name, suggestedName, confidence: "medium",
      quote: text, segmentIndex: 0, start: 8,
    }], text);
  }
});

test("false-positive guards reject verbs, adjectives, acronyms, and third-person mentions", () => {
  for (const text of [
    "Saya rasa kita sepakat.", "Saya Rasa kita sepakat.", "Saya Setuju.", "Saya Mohon bantuan sebentar.",
    "Saya Pikir demikian.", "Saya Sudah.", "Saya Ada di sini.", "Saya Bisa cek.",
    "Saya Mau dari awal.", "Saya Akan.", "Saya Lihat.", "Saya Kirim.", "I'm going to check.",
    "I'm Going to check.", "I'm Ready.", "I am Very excited.", "I am On my way.",
    "My name is rina.", "My name is RINA.", "My name is B.", "My name is Speaker.",
    "My name is Rina123.", "This is London.", "This is Going from one end to the other.",
    "Kalau bisa tolong kirim ke Pak Budi?", "Menurut Pak Budi proposal ini siap.",
    "Silakan Lanjut.", "Thanks, everyone.", "I said I'm Alice in the example.",
  ]) {
    assert.deepEqual(detectSpeakerNameHints(unnamed, [segment(first, text), segment(second, "Yes.")]), [], text);
  }
});

test("hints ignore named speakers, the local owner, assigned names, and failed clips", () => {
  const owner = { label: "Saya", name: "Saya" };
  const local = { label: "local", name: "You" };
  const renamed = { ...second, name: "riNA   puTri" };
  assert.deepEqual(detectSpeakerNameHints([first, renamed, local, owner], [
    segment(local, "My name is Luna."), segment(owner, "Nama saya Dewi."),
    segment(renamed, "Nama saya Maria."), segment(first, "Nama saya Rina Putri."),
    { ...segment(first, "My name is Alice."), failed: true },
  ]), []);
});

test("handoffs require a nonempty reply within two segments and do not skip another speaker", () => {
  const address = segment(facilitator, "Silakan Joko.");
  const continuation = segment(facilitator, "About the rollout.");
  const reply = segment(second, "Sure.");
  const namedReply = { label: "named", name: "Dani" };
  const speakers = [...unnamed, facilitator, namedReply];
  assert.equal(detectSpeakerNameHints(speakers, [address, reply])[0]?.label, second.label);
  assert.deepEqual(detectSpeakerNameHints(speakers, [address, continuation, continuation, reply]), []);
  assert.deepEqual(detectSpeakerNameHints(speakers, [address, segment(namedReply, "I can."), reply]), []);
  assert.deepEqual(detectSpeakerNameHints(speakers, [address, { ...reply, failed: true }]), []);
  assert.deepEqual(detectSpeakerNameHints(speakers, [address, { ...reply, text: "  " }]), []);
});

test("highest confidence wins per speaker, then earliest evidence", () => {
  const segments = [
    segment(facilitator, "Over to you, Dani."), segment(first, "Okay."),
    segment(first, "Nama saya Rina.", 20), segment(first, "Nama saya Ayu.", 24),
  ];
  const [hint] = detectSpeakerNameHints([...unnamed, facilitator], segments);
  assert.equal(hint?.suggestedName, "Rina");
  assert.equal(hint?.segmentIndex, 2);
});

test("duplicate names require a unique confidence or count winner", () => {
  const one = segment(first, "My name is Rina.");
  const two = segment(second, "Nama saya Rina.");
  const speakers = [...unnamed, facilitator];
  assert.deepEqual(detectSpeakerNameHints(speakers, [one, two]), []);
  assert.deepEqual(detectSpeakerNameHints(speakers, [one, two, two]).map((hint) => hint.label), [second.label]);
  const handoff = [segment(facilitator, "Silakan Rina."), segment(second, "Okay.")];
  assert.deepEqual(detectSpeakerNameHints(speakers, [...handoff, ...handoff, one]).map((hint) => hint.label), [first.label]);
});

test("quotes retain the cue when it occurs late in a long segment", () => {
  const text = `${"Let's review the plan. ".repeat(10)}Halo, saya Rina. ${"Here is my update. ".repeat(10)}`;
  const [hint] = detectSpeakerNameHints(unnamed, [segment(first, text, 52)]);
  assert.match(hint.quote, /Halo, saya Rina\./u);
  assert.ok(hint.quote.length <= 120);
  assert.equal(hint.start, 52);
});

test("skips text normalization when neither speaker nor reply speaker is unnamed", () => {
  const named = [{ label: "a", name: "Dina" }, { label: "b", name: "Rafi" }];
  assert.deepEqual(detectSpeakerNameHints(named, [
    segment(named[0], "Halo, saya Dina Putri. Silakan Rafi."),
    segment(named[1], "Nama saya Rafi Pratama."),
  ]), []);
  assert.deepEqual(detectSpeakerNameHints([...named, first], [
    segment(named[0], "Silakan Budi."),
    segment(first, "Okay."),
  ]).map((hint) => [hint.label, hint.suggestedName]), [[first.label, "Budi"]]);
});
