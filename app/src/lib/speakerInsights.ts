import type { Segment, Speaker } from "../api";

interface SpeakerAnalytics extends Speaker {
  index: number;
  talkSeconds: number;
  sharePct: number;
  turnCount: number;
  longestMonologueSeconds: number;
  wordCount: number;
  wordsPerMinute: number | null;
}

export function computeSpeakerAnalytics(speakers: readonly Speaker[], segments: readonly Segment[]) {
  const metrics: SpeakerAnalytics[] = speakers.map((speaker, index) => ({
    ...speaker, index, talkSeconds: 0, sharePct: 0, turnCount: 0,
    longestMonologueSeconds: 0, wordCount: 0, wordsPerMinute: null,
  }));
  const byLabel = new Map(metrics.map((speaker) => [speaker.label, speaker]));
  let totalTalkSeconds = 0;
  let previous: Segment | undefined;
  let runSeconds = 0;

  for (const segment of segments) {
    const seconds = Math.max(0, segment.end - segment.start);
    totalTalkSeconds += seconds;
    const preceding = previous;
    const sameTurn = preceding !== undefined && preceding.speaker === segment.speaker;
    runSeconds = sameTurn && segment.start - preceding.end <= 2 ? runSeconds + seconds : seconds;
    previous = segment;

    const speaker = byLabel.get(segment.speaker);
    if (!speaker) continue;
    speaker.talkSeconds += seconds;
    if (!sameTurn) speaker.turnCount += 1;
    speaker.longestMonologueSeconds = Math.max(speaker.longestMonologueSeconds, runSeconds);
    speaker.wordCount += segment.text.match(/\S+/gu)?.length ?? 0;
  }

  for (const speaker of metrics) {
    if (totalTalkSeconds > 0) speaker.sharePct = Math.round(100 * speaker.talkSeconds / totalTalkSeconds);
    if (speaker.talkSeconds >= 10 && speaker.wordCount > 0) {
      speaker.wordsPerMinute = Math.round(60 * speaker.wordCount / speaker.talkSeconds);
    }
  }
  return { speakers: metrics, totalTalkSeconds };
}

interface NameHint {
  label: Speaker["label"];
  currentName: Speaker["name"];
  suggestedName: string;
  confidence: "high" | "medium";
  quote: string;
  segmentIndex: number;
  start: number;
}

interface NameEvidence {
  name: string;
  offset: number;
}

const HONORIFIC = String.raw`(?:bapak|bang|ibu|kak|mas|mbak|pak|bu)\.?\s+`;
const LEADING_HONORIFIC = new RegExp(`^${HONORIFIC}`, "iu");
const ANY_HONORIFIC = new RegExp(String.raw`(?<![\p{L}\p{N}])${HONORIFIC}`, "giu");
const PROPER_WORD = /^\p{Lu}[\p{L}\p{M}]{1,23}(?![\p{L}\p{M}\p{N}_'’/-])/u;
const STOPWORDS = new Set(`
  ada adalah agak aja akan aku alias ambil anda apa apakah atau ayo baik bapak baru bawa belakangan
  belakang belum benar bentar berangkat berada berarti berbagai berbicara berharap berikan berpikir bersedia
  bersama bertanya besok betul biasa bilang bisa boleh buat bukan buka bu butuh cabut coba cukup cuma dan dari
  datang dekat dengan dengar di dia dulu dua emang enak enggak gak gimana habis hadir halo hampir harus hati
  hebat hingga ibu ikut ingin ini itu jadi jalan jangan jawab jelas juga kadang kalian kalau kami kamu kan
  kapan kasih kata ke keluar kembali kenal kenapa kerja kira kita kok kurang lagi lain langsung
  lanjut lewat liat lihat lupa maaf mari masih mas masuk mau mbak memang membantu membawa memberi membuat
  membaca mendengarkan mendapat menerima mengenai mengirim mengikuti mengundang menurut merasa mereka mikir
  milik minta misalnya mohon mulai mungkin nanti ngga nggak nih oke ok paling pak pakai pasti perlu pernah pergi
  perkenalkan pilih pikir punya rasa rekan rencana ragu rapat satu saja sama sampai sangat sadar saya sekarang
  sedang sedikit segera seharusnya sebagian selesai selamat sendiri selanjutnya sepakat seperti serius setelah
  setuju siap silakan sini sebenarnya suka sudah sukses tahu tadi tambah tanya tapi telat teman temu tentang
  terima tetap tidak tiba tolong tunggu turut umumnya untuk wakil yakin yang yuk ya cek bantu kirim kak bang
  able about actually after afraid again all almost alright also already always am an and another are as at
  available back bad basically better being best both busy by call called can could certain close coming
  comfortable confident concerned confused currently definitely delighted done down doing doubtful due early
  easy either enough equal excited fairly feeling fine first following for free from full getting glad good
  going gonna grateful great happy having he hello help here hey hi home hoping how honestly hungry in
  interested into just kind late leading leaving less like listening little local looking lost lucky making
  meeting more most much my nearly nervous new next nice no none nor not now of off okay on one only open
  otherwise out over part per personally perhaps please positive pretty probably put quite rather ready
  project really review right said saying second seeing sending she sick since so some sorry speaking still sure taking team
  talking telling than thank thanks that the their them then there these they thing thinking this those through
  tired to today together tomorrow too totally trying unsure until up used very waiting walking want was we
  well were what when where whether which while who why will willing with working worried would yes yesterday
  yet you your dr mr mrs ms prof speaker
`.trim().split(/\s+/u));

const SELF_INTRO = /(?:^|[.!?,…]\s*)(?:(?<explicit>nama\s+saya|perkenalkan,?\s+saya|(?:halo|selamat\s+(?:pagi|siang|sore|malam)),?\s+saya|my\s+name\s+is|(?:hi|hello|hey),?\s+(?:i['’]m|i\s+am|this\s+is))|(?<from>ini|this\s+is)|saya|i['’]m|i\s+am)\s+/giu;
const INTRO_SOURCE = /^(?:dari|from)\s+[\p{L}\p{N}]/iu;
const SHORT_INTRO_END = /^(?:$|[,.!?;:…]|(?:dan|and)\b)/iu;
const HANDOFF_PREFIX = /^(?:(?<opinion>menurut)|silakan|lanjut|gimana|tolong|makasih|terima\s+kasih|go\s+ahead|over\s+to\s+you|what\s+do\s+you\s+think|thanks)(?:\s*,\s*|\s+)/iu;
const ENGLISH_REQUEST = /^,\s*(?:can|could)\s+you\b/iu;
const THIRD_PERSON_ADDRESS = /(?:^|[^\p{L}])(?:ke|dari|untuk|dengan|tentang|oleh|kata|menurut|to|for|with|about|by|from)\s*$/iu;

const nameKey = (name: string) => name.normalize("NFKC").trim().replace(/\s+/gu, " ").toLowerCase();

function personWord(text: string) {
  const word = PROPER_WORD.exec(text)?.[0];
  if (word && /\p{Ll}/u.test(word) && !STOPWORDS.has(nameKey(word))) return word;
}

function readName(text: string) {
  const withoutTitle = text.replace(LEADING_HONORIFIC, "");
  const first = personWord(withoutTitle);
  if (!first) return;
  const afterFirst = withoutTitle.slice(first.length).trimStart();
  const last = personWord(afterFirst);
  return last
    ? { name: `${first} ${last}`, rest: afterFirst.slice(last.length).trimStart() }
    : { name: first, rest: afterFirst };
}

function selfIntroduction(text: string): NameEvidence | undefined {
  for (const match of text.matchAll(SELF_INTRO)) {
    const candidate = readName(text.slice(match.index + match[0].length));
    if (!candidate) continue;
    const from = INTRO_SOURCE.test(candidate.rest);
    if (from || !match.groups?.from && (match.groups?.explicit || SHORT_INTRO_END.test(candidate.rest))) {
      return { name: candidate.name, offset: match.index };
    }
  }
}

function addressedName(text: string): NameEvidence | undefined {
  let offset = 0;
  for (const sentence of text.split(/(?<=[.!?…])\s+(?=\p{L})/u)) {
    const prefix = HANDOFF_PREFIX.exec(sentence);
    const candidate = readName(sentence.slice(prefix?.[0].length ?? 0));
    if (candidate && (
      prefix && (!prefix.groups?.opinion || candidate.rest.startsWith(",") || sentence.endsWith("?"))
      || !prefix && (ENGLISH_REQUEST.test(candidate.rest)
        || LEADING_HONORIFIC.test(sentence) && candidate.rest.startsWith(","))
    )) return { name: candidate.name, offset };

    for (const title of sentence.matchAll(ANY_HONORIFIC)) {
      if (THIRD_PERSON_ADDRESS.test(sentence.slice(0, title.index))) continue;
      const address = readName(sentence.slice(title.index));
      if (address?.rest.startsWith("?")) return { name: address.name, offset: offset + title.index };
    }
    offset += sentence.length + 1;
  }
}

function evidenceQuote(text: string, offset: number) {
  if (text.length <= 120) return text;
  const start = Math.max(0, offset - 20);
  const end = start + 118;
  return `${start > 0 ? "…" : ""}${text.slice(start, end).trim()}${end < text.length ? "…" : ""}`;
}

function isUnnamed({ label, name }: Speaker) {
  const isOwner = /^(?:you|saya)$/iu;
  return !isOwner.test(label.trim()) && !isOwner.test(name.trim())
    && (name === label || /^speaker[\s_]+\d+$/iu.test(name.trim()));
}

export function detectSpeakerNameHints(speakers: readonly Speaker[], segments: readonly Segment[]): NameHint[] {
  const unnamed = new Map(speakers.filter(isUnnamed).map((speaker) => [speaker.label, speaker]));
  if (unnamed.size === 0) return [];
  const assigned = new Set(speakers.map((speaker) => nameKey(speaker.name)));
  const best = new Map<Speaker["label"], NameHint>();
  const counts = new Map<Speaker["label"], Map<string, number>>();

  function collect(speaker: Speaker, evidence: NameEvidence, confidence: NameHint["confidence"], segmentIndex: number, text: string) {
    const key = nameKey(evidence.name);
    if (assigned.has(key)) return;
    const tally = counts.get(speaker.label) ?? new Map<string, number>();
    tally.set(key, (tally.get(key) ?? 0) + 1);
    counts.set(speaker.label, tally);

    const current = best.get(speaker.label);
    if (current && (current.confidence === "high" || confidence === "medium")) return;
    best.set(speaker.label, {
      label: speaker.label, currentName: speaker.name, suggestedName: evidence.name, confidence,
      quote: evidenceQuote(text, evidence.offset), segmentIndex, start: segments[segmentIndex].start,
    });
  }

  segments.forEach((segment, index) => {
    if (segment.failed) return;
    const speaker = unnamed.get(segment.speaker);
    const next = segments[index + 1];
    const reply = next?.speaker === segment.speaker ? segments[index + 2] : next;
    const recipient = reply && reply.speaker !== segment.speaker && !reply.failed ? unnamed.get(reply.speaker) : undefined;
    const validRecipient = recipient && reply?.text.trim() ? recipient : undefined;
    if (!speaker && !validRecipient) return;

    const text = segment.text.trim().replace(/\s+/gu, " ").normalize("NFC");
    if (!text) return;
    const intro = speaker && selfIntroduction(text);
    if (intro) collect(speaker, intro, "high", index, text);
    const address = validRecipient && addressedName(text);
    if (address) collect(validRecipient, address, "medium", index, text);
  });

  const byName = new Map<string, NameHint[]>();
  for (const hint of best.values()) {
    const key = nameKey(hint.suggestedName);
    const contenders = byName.get(key) ?? [];
    contenders.push(hint);
    byName.set(key, contenders);
  }
  const rank = (hint: NameHint) => Number(hint.confidence === "high");
  const support = (hint: NameHint) => counts.get(hint.label)?.get(nameKey(hint.suggestedName)) ?? 0;
  return Array.from(byName.values()).flatMap((contenders) => {
    const [first, second] = contenders.sort((a, b) => rank(b) - rank(a) || support(b) - support(a));
    return second && rank(first) === rank(second) && support(first) === support(second) ? [] : [first];
  }).sort((a, b) => a.segmentIndex - b.segmentIndex);
}
