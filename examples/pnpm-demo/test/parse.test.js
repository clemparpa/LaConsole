import { test } from "node:test";
import assert from "node:assert/strict";
import { parse } from "../src/duration.js";

test("parse lit les unités courantes", () => {
  assert.equal(parse("1h"), 3600000);
  assert.equal(parse("2 days"), 172800000);
});

test("parse refuse un texte illisible", () => {
  assert.throws(() => parse("bientôt"), /illisible/);
});
