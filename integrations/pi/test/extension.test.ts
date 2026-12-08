// L'extension branchée sur un faux `pi` qui enregistre les gestionnaires,
// avec le vrai binaire de la console.

import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

import setup, { compareVersions, INIT_COMMAND, MIN_PI_VERSION, TOOL_NAME, type Host } from "../src/extension.ts";
import { binary, cargoVersion, initRepo, tempDir } from "./helpers.ts";

type Handler = (event: any, ctx: any) => any;

interface Fake {
  pi: ExtensionAPI;
  handlers: Map<string, Handler[]>;
  tools: Map<string, any>;
  commands: Map<string, any>;
  active: string[];
  notes: { message: string; type?: string }[];
  ctx(cwd: string, trusted?: boolean): any;
  emit(name: string, event?: any, ctx?: any): Promise<any[]>;
}

/** Outils présents avant l'extension : ceux de pi, et ceux d'une autre extension. */
const OTHER_TOOLS = [
  { name: "read", sourceInfo: { path: "builtin:read" } },
  { name: "bash", sourceInfo: { path: "builtin:bash" } },
  { name: "jira", sourceInfo: { path: "/home/u/.pi/agent/extensions/jira.ts" } },
];

function fakePi(): Fake {
  const handlers = new Map<string, Handler[]>();
  const tools = new Map<string, any>();
  const commands = new Map<string, any>();
  const notes: { message: string; type?: string }[] = [];
  const fake: Fake = {
    handlers,
    tools,
    commands,
    notes,
    active: ["read", "bash", "jira"],
    pi: {
      on: (name: string, handler: Handler) => {
        handlers.set(name, [...(handlers.get(name) ?? []), handler]);
        return () => undefined;
      },
      registerTool: (tool: any) => {
        tools.set(tool.name, tool);
        fake.active.push(tool.name);
      },
      registerCommand: (name: string, options: any) => commands.set(name, options),
      getActiveTools: () => [...fake.active],
      setActiveTools: (names: string[]) => {
        fake.active = [...names];
      },
      getAllTools: () => [
        ...OTHER_TOOLS,
        ...[...tools.keys()].map((name) => ({ name, sourceInfo: { path: "/pkg/la-console/extensions/la-console.ts" } })),
      ],
      getCommands: () => [],
    } as unknown as ExtensionAPI,
    ctx: (cwd: string, trusted = false) => ({
      cwd,
      hasUI: false,
      mode: "print",
      isProjectTrusted: () => trusted,
      sessionManager: { getSessionId: () => "session-1" },
      ui: { notify: (message: string, type?: string) => notes.push({ message, type }) },
    }),
    emit: async (name, event = {}, ctx = undefined) => {
      const results = [];
      for (const handler of handlers.get(name) ?? []) {
        results.push(await handler({ type: name, ...event }, ctx));
      }
      return results;
    },
  };
  return fake;
}

function host(overrides: Partial<Host> = {}): Host & { agentDir: string } {
  return {
    piVersion: "1.1.0",
    agentDir: tempDir("pi-agent-"),
    hasTrustRequiringProjectResources: (cwd: string) => existsSync(join(cwd, ".pi")),
    resolveBinary: async () => binary(),
    ...overrides,
  } as Host & { agentDir: string };
}

async function started(root: string, h = host(), trusted = false) {
  const fake = fakePi();
  setup(fake.pi, h);
  const ctx = fake.ctx(root, trusted);
  await fake.emit("session_start", { reason: "startup" }, ctx);
  return { fake, ctx, h };
}

function run(fake: Fake, ctx: any, cmd: string) {
  return fake.tools.get(TOOL_NAME).execute("id-1", { cmd }, undefined, undefined, ctx);
}

function journal(h: { agentDir: string }): Record<string, any>[] {
  const dir = join(h.agentDir, "la-console", "journal");
  const [file] = readdirSync(dir);
  return readFileSync(join(dir, file), "utf8")
    .trim()
    .split("\n")
    .map((line) => JSON.parse(line));
}

test("seul l'outil console reste actif, les autres extensions sont signalées", async () => {
  const { fake } = await started(initRepo());
  assert.deepEqual(fake.active, [TOOL_NAME]);
  assert.ok(fake.commands.has(INIT_COMMAND));
  const warning = fake.notes.find((n) => n.type === "warning");
  assert.match(warning?.message ?? "", /jira\.ts/);
  assert.doesNotMatch(warning?.message ?? "", /builtin|la-console\.ts/);
  // Un outil réactivé en cours de session est retiré avant la requête suivante.
  fake.active.push("bash");
  await fake.emit("before_agent_start");
  assert.deepEqual(fake.active, [TOOL_NAME]);
});

test("tout autre appel d'outil est bloqué, imbriqué ou non, et journalisé", async () => {
  const { fake, h } = await started(initRepo());
  for (const event of [
    { toolName: "bash", input: { command: "cat .env" } },
    { toolName: "read", input: { path: "a" } },
    { toolName: "mcp__x__y", input: {} },
    { toolName: "write", input: {}, parentToolCallId: "p" },
  ]) {
    const [result] = await fake.emit("tool_call", { toolCallId: "t", ...event });
    assert.equal(result?.block, true, event.toolName);
    assert.match(result.reason, /bloqué/);
  }
  const [allowed] = await fake.emit("tool_call", { toolCallId: "t", toolName: TOOL_NAME, input: { cmd: "ls" } });
  assert.equal(allowed, undefined);
  const blocked = journal(h).filter((e) => e.event === "blocked");
  assert.deepEqual(
    blocked.map((e) => [e.tool, e.nested]),
    [
      ["bash", false],
      ["read", false],
      ["mcp__x__y", false],
      ["write", true],
    ],
  );
});

test("la confiance projet est toujours refusée", async () => {
  const fake = fakePi();
  setup(fake.pi, host());
  assert.deepEqual(await fake.emit("project_trust", { cwd: "/x" }), [{ trusted: "no" }]);
});

test("un projet rendu de confiance avec un .pi : tout est bloqué, console comprise", async () => {
  const root = initRepo();
  const { mkdirSync } = await import("node:fs");
  mkdirSync(join(root, ".pi"));
  const { fake, ctx } = await started(root, host(), true);
  assert.deepEqual(fake.active, []);
  assert.ok(fake.notes.some((n) => n.type === "error" && /confiance/.test(n.message)));
  const [result] = await fake.emit("tool_call", { toolCallId: "t", toolName: TOOL_NAME, input: { cmd: "ls" } });
  assert.equal(result?.block, true);
  await assert.rejects(run(fake, ctx, "ls"), /confiance/);
});

test("pi trop ancien ou sans les API : l'extension refuse de démarrer", async () => {
  for (const h of [
    host({ piVersion: "1.0.9" }),
    host({ piVersion: undefined }),
    host({ hasTrustRequiringProjectResources: undefined }),
    host({ agentDir: "" }),
  ]) {
    const fake = fakePi();
    setup(fake.pi, h);
    assert.equal(fake.tools.size, 0);
    assert.equal(fake.commands.size, 0);
    const [result] = await fake.emit("tool_call", { toolCallId: "t", toolName: "read", input: {} });
    assert.equal(result?.block, true);
    await fake.emit("session_start", { reason: "startup" }, fake.ctx("/x"));
    assert.deepEqual(fake.active, []);
    assert.ok(fake.notes.some((n) => n.type === "error"));
  }
});

test("l'outil console exécute la commande et journalise requête et réponse", async () => {
  const { fake, ctx, h } = await started(initRepo());
  try {
    const result = await run(fake, ctx, "echo bonjour && echo x > .pi/a");
    assert.equal(result.content[0].text, "bonjour\n[stderr]\n" + result.details.stderr.trimEnd() + "\n[code 2, denied]");
    const entries = journal(h);
    assert.ok(entries.some((e) => e.event === "request" && e.cmd.startsWith("echo bonjour")));
    assert.ok(entries.some((e) => e.event === "response" && e.response.kind === "denied"));
  } finally {
    await fake.emit("session_shutdown");
  }
});

test("sans la-console.toml : refus qui renvoie à /la-console-init, puis initialisation par l'humain", async () => {
  const root = tempDir("la-console-vide-");
  const { fake, ctx } = await started(root);
  assert.ok(fake.notes.some((n) => n.message.includes(`/${INIT_COMMAND}`)));
  await assert.rejects(run(fake, ctx, "ls"), new RegExp(`/${INIT_COMMAND}`));
  await fake.commands.get(INIT_COMMAND).handler("", ctx);
  assert.ok(existsSync(join(root, "la-console.toml")));
  try {
    assert.equal((await run(fake, ctx, "echo ok")).content[0].text, "ok");
  } finally {
    await fake.emit("session_shutdown");
  }
  fake.notes.length = 0;
  await fake.commands.get(INIT_COMMAND).handler("", ctx);
  assert.match(fake.notes[0].message, /existe déjà/);
});

test("compareVersions", () => {
  assert.equal(compareVersions("1.1.0", MIN_PI_VERSION), 0);
  assert.ok(compareVersions("1.10.0", "1.9.9") > 0);
  assert.ok(compareVersions("0.99.2", "1.1.0") < 0);
  assert.ok(compareVersions("abc", "1.1.0") < 0);
});

test("le paquet npm a la version de la crate (D6t.2)", () => {
  const pkg = JSON.parse(readFileSync(join(import.meta.dirname, "..", "package.json"), "utf8"));
  assert.equal(pkg.version, cargoVersion());
});
