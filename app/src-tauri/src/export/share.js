"use strict";

const date = document.querySelector("time[data-epoch]");
const created = new Date(Number(date.dataset.epoch) * 1000);
if (Number.isFinite(created.getTime())) {
  date.dateTime = created.toISOString();
  date.textContent = new Intl.DateTimeFormat(document.documentElement.lang, { dateStyle: "long" }).format(created);
}

const root = document.documentElement;
const theme = document.getElementById("theme");
const preference = matchMedia("(prefers-color-scheme: dark)");
function updateTheme() {
  const dark = root.dataset.theme ? root.dataset.theme === "dark" : preference.matches;
  theme.setAttribute("aria-pressed", String(dark));
}
theme.addEventListener("click", () => {
  root.dataset.theme = theme.getAttribute("aria-pressed") === "true" ? "light" : "dark";
  updateTheme();
});
preference.addEventListener("change", updateTheme);
updateTheme();
theme.hidden = false;

const query = document.getElementById("query");
const onlyHighlighted = document.getElementById("only-highlighted");
const pills = [...document.querySelectorAll("#speakers button")];
const rows = [...document.querySelectorAll("#segments .segment")].map((row) => {
  const content = row.querySelector(".segment-text");
  const name = row.querySelector("strong");
  return { row, content, name, text: content.textContent, speaker: name.textContent };
});
let speaker = "";
let previousQuery;

function emphasize(node, text, pattern) {
  if (!pattern) {
    node.textContent = text;
    return;
  }
  const fragment = document.createDocumentFragment();
  let offset = 0;
  for (const match of text.matchAll(pattern)) {
    fragment.append(text.slice(offset, match.index));
    const mark = document.createElement("mark");
    mark.textContent = match[0];
    fragment.append(mark);
    offset = match.index + match[0].length;
  }
  fragment.append(text.slice(offset));
  node.replaceChildren(fragment);
}

function filter() {
  const term = query.value.trim();
  const escaped = term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const pattern = term ? new RegExp(escaped, "giu") : null;
  let count = 0;
  for (const { row, content, name, text, speaker: label } of rows) {
    const matches = !pattern || text.search(pattern) >= 0 || label.search(pattern) >= 0;
    row.hidden = !matches || (speaker !== "" && row.dataset.speaker !== speaker)
      || (onlyHighlighted?.checked && !row.hasAttribute("data-bookmarked"));
    if (!row.hidden) count++;
    if (term !== previousQuery) {
      emphasize(content, text, pattern);
      emphasize(name, label, pattern);
    }
  }
  previousQuery = term;
  document.getElementById("count").textContent = `${count} ${count === 1 ? "segment" : "segments"}`;
  document.getElementById("empty").hidden = count !== 0;
}

function selectSpeaker(id) {
  speaker = id;
  for (const pill of pills) pill.setAttribute("aria-pressed", String(pill.dataset.speaker === id));
}

query.addEventListener("input", filter);
onlyHighlighted?.addEventListener("change", filter);
for (const pill of pills) {
  pill.addEventListener("click", () => {
    selectSpeaker(pill.dataset.speaker);
    filter();
  });
}

let jumpTimer;
let jumped;
document.addEventListener("click", (event) => {
  const link = event.target.closest("a.citation");
  if (!link || event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
  const row = document.getElementById(link.hash.slice(1));
  if (!row) return;
  event.preventDefault();
  if (row.hidden) {
    query.value = "";
    selectSpeaker("");
    if (onlyHighlighted) onlyHighlighted.checked = false;
    filter();
  }
  clearTimeout(jumpTimer);
  jumped?.classList.remove("jumped");
  jumped = row;
  row.classList.add("jumped");
  row.focus({ preventScroll: true });
  row.scrollIntoView({ block: "center" });
  jumpTimer = setTimeout(() => row.classList.remove("jumped"), 1800);
});

document.getElementById("filters").hidden = false;
filter();
