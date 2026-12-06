import assert from "node:assert/strict";
import { chmodSync, mkdirSync, writeFileSync } from "node:fs";
import { delimiter, join } from "node:path";
import { test } from "node:test";

import { findOnPath } from "../src/binary.ts";
import { tempDir } from "./helpers.ts";

function fakeBinary(dir: string, mode = 0o755): string {
  mkdirSync(dir, { recursive: true });
  const path = join(dir, "la-console");
  writeFileSync(path, "");
  chmodSync(path, mode);
  return path;
}

test("trouve le premier la-console exécutable du PATH", { skip: process.platform === "win32" }, () => {
  const base = tempDir("path-");
  const root = join(base, "repo");
  const notExec = fakeBinary(join(base, "a"), 0o644);
  const good = fakeBinary(join(base, "b"));
  fakeBinary(join(base, "c"));
  const env = { PATH: [join(base, "vide"), notExec.replace(/\/la-console$/, ""), join(base, "b"), join(base, "c")].join(delimiter) };
  assert.equal(findOnPath(root, env, "linux"), good);
  assert.equal(findOnPath(root, { PATH: join(base, "vide") }, "linux"), undefined);
});

test("ignore les entrées relatives du PATH et tout ce qui est sous le dépôt", { skip: process.platform === "win32" }, () => {
  const root = tempDir("repo-");
  fakeBinary(root);
  fakeBinary(join(root, "bin"));
  const env = { PATH: [".", "", "bin", root, join(root, "bin")].join(delimiter) };
  const cwd = process.cwd();
  process.chdir(root);
  try {
    assert.equal(findOnPath(root, env, "linux"), undefined);
  } finally {
    process.chdir(cwd);
  }
});

test("sous Windows, seul la-console.exe convient", () => {
  const dir = tempDir("win-");
  writeFileSync(join(dir, "la-console.cmd"), "");
  const env = { PATH: dir };
  assert.equal(findOnPath(tempDir("repo-"), env, "win32"), undefined);
  writeFileSync(join(dir, "la-console.exe"), "");
  assert.equal(findOnPath(tempDir("repo-"), env, "win32"), join(dir, "la-console.exe"));
});
