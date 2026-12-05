import { test } from "node:test";
import assert from "node:assert/strict";
import { humanize } from "../src/duration.js";

test("humanize arrondit à l'unité lisible", () => {
  assert.equal(humanize(90000), "2m");
  assert.equal(humanize(3600000), "1h");
});
