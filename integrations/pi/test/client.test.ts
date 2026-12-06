import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { ConsoleClient, ConsoleError, formatResponse } from "../src/client.ts";
import { binary, initRepo } from "./helpers.ts";

test("exécute des commandes dans le dépôt, une ligne JSON par requête", async () => {
  const root = initRepo();
  writeFileSync(join(root, "a.txt"), "un\ndeux\n");
  const events: Record<string, unknown>[] = [];
  const client = new ConsoleClient({ binary: binary(), root, onEvent: (e) => events.push(e) });
  try {
    const r = await client.exec("cat a.txt | wc -l");
    assert.equal(r.ok, true);
    assert.equal(r.stdout.trim(), "2");
    // Une ligne de commande multiligne reste une seule requête.
    const heredoc = await client.exec("cat <<'EOF' > b.txt\nx\ny\nEOF\ncat b.txt");
    assert.equal(heredoc.stdout, "x\ny\n");
    const denied = await client.exec("echo x > .pi/settings.json");
    assert.equal(denied.ok, false);
    assert.equal(denied.kind, "denied");
    assert.equal(events.filter((e) => e.event === "start").length, 1);
  } finally {
    client.close();
  }
});

test("les requêtes concurrentes passent une par une", async () => {
  const client = new ConsoleClient({ binary: binary(), root: initRepo() });
  try {
    const replies = await Promise.all(["echo 1", "echo 2", "echo 3"].map((cmd) => client.exec(cmd)));
    assert.deepEqual(
      replies.map((r) => r.stdout),
      ["1\n", "2\n", "3\n"],
    );
  } finally {
    client.close();
  }
});

test("relance la console après un arrêt ou une annulation", async () => {
  const events: Record<string, unknown>[] = [];
  const client = new ConsoleClient({ binary: binary(), root: initRepo(), onEvent: (e) => events.push(e) });
  try {
    assert.equal((await client.exec("echo a")).stdout, "a\n");
    client.close();
    assert.equal((await client.exec("echo b")).stdout, "b\n");
    const controller = new AbortController();
    controller.abort();
    await assert.rejects(client.exec("echo c", controller.signal), ConsoleError);
    assert.equal((await client.exec("echo d")).stdout, "d\n");
    assert.equal(events.filter((e) => e.event === "start").length, 2);
  } finally {
    client.close();
  }
});

test("un dépôt sans la-console.toml : l'arrêt de la console est expliqué", async () => {
  const { tempDir } = await import("./helpers.ts");
  const client = new ConsoleClient({ binary: binary(), root: tempDir("la-console-vide-") });
  try {
    await assert.rejects(client.exec("ls"), (error: Error) => {
      assert.ok(error instanceof ConsoleError);
      assert.match(error.message, /la console s'est arrêtée/);
      assert.match(error.message, /la-console\.toml/);
      return true;
    });
  } finally {
    client.close();
  }
});

test("un binaire absent : erreur de lancement", async () => {
  const client = new ConsoleClient({ binary: "/nexiste/pas/la-console", root: initRepo() });
  await assert.rejects(client.exec("ls"), /lancement de .* impossible/);
});

test("formatResponse : sortie, stderr, troncature et code", () => {
  assert.equal(formatResponse({ ok: true, code: 0, stdout: "", stderr: "", truncated: false }), "(aucune sortie)");
  assert.equal(formatResponse({ ok: true, code: 0, stdout: "a\n", stderr: "", truncated: false }), "a");
  assert.equal(
    formatResponse({ ok: false, code: 2, stdout: "a\n", stderr: "denied: x\n", truncated: true, kind: "denied" }),
    "a\n[stderr]\ndenied: x\n[sortie tronquée]\n[code 2, denied]",
  );
});
