const WORD = /[\p{L}\p{N}][\p{L}\p{M}\p{N}]*(?:[-‐‑'’][\p{L}\p{N}][\p{L}\p{M}\p{N}]*)*/gu;
const STOPWORDS = new Set(`
  ada adalah agar akan aku anda antara apa apabila atau belum bisa buat bagi baru cukup dalam dan dapat dari
  dengan dia diri dulu hanya hari harus hingga ia ini itu jadi jangan juga kalau kami kamu karena ke kembali
  ketika kita kok lagi lah lebih lalu masih mau memang mereka mulai nah nanti pada paling para perlu pernah
  pun saja sama sampai sangat saat saya sebab sebagai sebelum sedang sekarang sejak selain semua semakin
  seperti setelah setiap sini soal sudah supaya tadi tanpa tapi telah tentu tentang terus tetapi tidak tiap
  tolong tuh untuk waduh wah ya yaitu yakni yang yuk
  a about above after again all also am an and any are aren't as at be because been before being below between
  both but by can can't cannot could couldn't did didn't do does doesn't doing don't down during each few for
  from further had hadn't has hasn't have haven't having he he'd he'll he's her here here's hers herself him
  himself his how i i'd i'll i'm i've if in into is isn't it it's its itself just let's me more most much my
  myself need no nor not now of off oh on once only or other ought our ours ourselves out over own really same
  shall she she'd she'll she's should shouldn't so some still such than that that's the their theirs them
  themselves then there there's these they they'd they'll they're they've this those through to too under until
  up us very was wasn't we we'd we'll we're we've were weren't what what's when where which while who whom why
  will with won't would wouldn't yes yet you you'd you'll you're you've your yours yourself yourselves
`.trim().split(/\s+/u));

export function glossaryTermKey(term: string): string {
  return term.trim().toLowerCase();
}

function isTerm(word: string): boolean {
  return /\p{L}/u.test(word) && /[\p{L}\p{N}].*[\p{L}\p{N}]/u.test(word) &&
    !STOPWORDS.has(word.toLowerCase().replaceAll("’", "'"));
}

function isProper(word: string): boolean {
  return /^\p{Lu}/u.test(word) && isTerm(word);
}

export function suggestGlossaryTerms(before: string, after: string, existingGlossary: readonly string[]): string[] {
  const previous = [...before.matchAll(WORD)].map(([word]) => word);
  const next = [...after.matchAll(WORD)];
  let start = 0;
  let previousEnd = previous.length;
  let nextEnd = next.length;
  while (start < previousEnd && start < nextEnd && previous[start] === next[start][0]) start += 1;
  while (start < previousEnd && start < nextEnd && previous[previousEnd - 1] === next[nextEnd - 1][0]) {
    previousEnd -= 1;
    nextEnd -= 1;
  }
  if (nextEnd - start === 0 || nextEnd - start > 6) return [];

  const replaced = previous.slice(start, previousEnd);
  const originals = new Set(replaced);
  const originalKeys = new Set(replaced.map(glossaryTermKey));
  const seen = new Set(existingGlossary.map(glossaryTermKey));
  const suggestions: string[] = [];
  function add(term: string) {
    const key = glossaryTermKey(term);
    if (seen.has(key)) return;
    seen.add(key);
    suggestions.push(term);
  }

  for (let index = start; index < nextEnd && suggestions.length < 3;) {
    let end = index + 1;
    if (isProper(next[index][0])) {
      while (end < nextEnd && isProper(next[end][0]) &&
        /^\s+$/u.test(after.slice(next[end - 1].index + next[end - 1][0].length, next[end].index))) end += 1;
    }
    if (end - index >= 2 && end - index <= 3) {
      const group = next.slice(index, end).map(([word]) => word);
      if (group.some((word) => !originals.has(word))) add(group.join(" "));
    } else {
      for (const [word] of next.slice(index, end)) {
        if (suggestions.length >= 3) break;
        if (originals.has(word) || !isTerm(word)) continue;
        const spellingCorrection = replaced.length === nextEnd - start && /^\p{L}{3,}$/u.test(word) &&
          !originalKeys.has(glossaryTermKey(word));
        if (/[\p{Lu}\p{N}‐‑-]/u.test(word) || spellingCorrection) add(word);
      }
    }
    index = end;
  }
  return suggestions;
}
