import assert from "node:assert/strict";
import test from "node:test";
import { suggestGlossaryTerms } from "./glossarySuggest.ts";

test("suggests corrections after stripping shared words and treats case changes as edits", () => {
  assert.deepEqual(suggestGlossaryTerms("Hubungi seba besok.", "Hubungi Ceiba besok!", []), ["Ceiba"]);
  assert.deepEqual(suggestGlossaryTerms("Bahas uu pdp besok", "Bahas UU PDP besok", []), ["UU PDP"]);
  assert.deepEqual(suggestGlossaryTerms("API bertemu tim", "API bertemu tim.", []), []);
});

test("groups two- and three-word names without joining across punctuation", () => {
  assert.deepEqual(suggestGlossaryTerms("Bertemu budi santoso", "Bertemu Budi Santoso", []), ["Budi Santoso"]);
  assert.deepEqual(suggestGlossaryTerms("Hubungi pt nusantara digital", "Hubungi PT Nusantara Digital", []), ["PT Nusantara Digital"]);
  assert.deepEqual(suggestGlossaryTerms("Kontak bank mandiri, ojk", "Kontak Bank Mandiri, OJK", []), ["Bank Mandiri", "OJK"]);
});

test("retains internal apostrophes and hyphens and recognizes technical terms", () => {
  assert.deepEqual(suggestGlossaryTerms("Ask oconnor or oconnel", "Ask ‘O’Connor’ or O'Connell", []), ["O’Connor", "O'Connell"]);
  assert.deepEqual(suggestGlossaryTerms("Use old, draft, then version", "Use (e-KTP), API-v2, then v2", []), ["e-KTP", "API-v2", "v2"]);
  assert.deepEqual(suggestGlossaryTerms("Test graphql, postgres, iso", "Test GraphQL, PostgreSQL, ISO-27001", []), ["GraphQL", "PostgreSQL", "ISO-27001"]);
  assert.deepEqual(suggestGlossaryTerms("Use the hook", "Use useState, then the hook", []), ["useState"]);
});

test("suggests lowercase replacements and skips unchanged terms inside a changed span", () => {
  assert.deepEqual(suggestGlossaryTerms("Tinjau arsitekur besok", "Tinjau arsitektur besok", []), ["arsitektur"]);
  assert.deepEqual(suggestGlossaryTerms("Hubungi seba dan Budi soal ojk", "Hubungi Ceiba dan Budi soal OJK", []), ["Ceiba", "OJK"]);
  assert.deepEqual(suggestGlossaryTerms("Ask tomorrow", "Ask about onboarding tomorrow", []), []);
});

test("filters stopwords, pure numbers, and single characters even at the start of a sentence", () => {
  assert.deepEqual(suggestGlossaryTerms("saya dari dan kita belum pergi", "Yang tidak bisa akan sudah pergi", []), []);
  assert.deepEqual(suggestGlossaryTerms("and we can have it relatively", "The that with Would this relatively", []), []);
  assert.deepEqual(suggestGlossaryTerms("it is ready", "It’s just ready", []), []);
  assert.deepEqual(suggestGlossaryTerms("Use seven instead", "Use 27001, A, 2 instead", []), []);
});

test("deduplicates case-insensitively against the glossary and the current suggestions", () => {
  assert.deepEqual(suggestGlossaryTerms("Sebut seba, ojk, em", "Sebut Ceiba, OJK, Bank Mandiri", [" CEIBA ", "bank mandiri"]), ["OJK"]);
  assert.deepEqual(suggestGlossaryTerms("old, other, third, last", "Ceiba, CEIBA, OJK, ojk", []), ["Ceiba", "OJK"]);
});

test("skips deletions and rewrites of more than six words and caps suggestions at three", () => {
  assert.deepEqual(suggestGlossaryTerms("Use Ceiba today", "Use today", []), []);
  assert.deepEqual(suggestGlossaryTerms("Use this today", "Use Ceiba, OJK, KTP, SLA, GraphQL, ISO, API today", []), []);
  assert.deepEqual(suggestGlossaryTerms("Use this today", "Use Ceiba, OJK, KTP, SLA, GraphQL, ISO today", []), ["Ceiba", "OJK", "KTP"]);
});
