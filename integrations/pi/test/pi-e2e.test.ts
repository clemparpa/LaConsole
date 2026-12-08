// De bout en bout dans le vrai pi (version des devDependencies), avec un
// modèle factice : un serveur HTTP local qui parle l'API « chat
// completions » et joue un scénario fixe. Le dossier de configuration de pi
// est temporaire : la vraie configuration n'est jamais lue ni modifiée.

import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";
import { delimiter, dirname, join, resolve } from "node:path";
import { test } from "node:test";

import { binary, initRepo, tempDir } from "./helpers.ts";

const pkgDir = resolve(import.meta.dirname, "..");
/** CLI de pi lancée par node (pas de `pi.cmd` sous Windows) ; `PI_CLI` la remplace. */
const piCli =
  process.env.PI_CLI ?? join(pkgDir, "node_modules", "@earendil-works", "pi-coding-agent", "dist", "bundle", "cli.js");

type Step = { tool: string; args: Record<string, unknown> } | { text: string };

interface Seen {
  tools: string[];
  messages: { role: string; content?: unknown; tool_call_id?: string }[];
}

/** Serveur « chat completions » qui rejoue `steps`, une étape par requête. */
async function fakeModel(steps: Step[]) {
  const seen: Seen[] = [];
  const server = createServer(async (req: IncomingMessage, res: ServerResponse) => {
    let body = "";
    for await (const chunk of req) {
      body += chunk;
    }
    const request = JSON.parse(body) as {
      tools?: { function: { name: string } }[];
      messages: Seen["messages"];
    };
    seen.push({ tools: (request.tools ?? []).map((t) => t.function.name), messages: request.messages });
    const step = steps[seen.length - 1] ?? { text: "fin" };
    const chunk = (delta: unknown, finish: string | null) =>
      `data: ${JSON.stringify({
        id: "c",
        object: "chat.completion.chunk",
        created: 0,
        model: "m",
        choices: [{ index: 0, delta, finish_reason: finish }],
      })}\n\n`;
    res.writeHead(200, { "content-type": "text/event-stream" });
    if ("tool" in step) {
      res.write(
        chunk(
          {
            role: "assistant",
            tool_calls: [
              {
                index: 0,
                id: `call_${seen.length}`,
                type: "function",
                function: { name: step.tool, arguments: JSON.stringify(step.args) },
              },
            ],
          },
          null,
        ),
      );
      res.write(chunk({}, "tool_calls"));
    } else {
      res.write(chunk({ role: "assistant", content: step.text }, null));
      res.write(chunk({}, "stop"));
    }
    res.end("data: [DONE]\n\n");
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const { port } = server.address() as AddressInfo;
  return { seen, baseUrl: `http://127.0.0.1:${port}/v1`, close: () => server.close() };
}

function runPi(cwd: string, agentDir: string, prompt: string, extra: string[] = []): Promise<{ code: number; stdout: string; stderr: string }> {
  return new Promise((done) => {
    const child = execFile(
      process.execPath,
      [piCli, "-p", prompt, ...extra, "--no-session", "--provider", "fake", "--model", "m", "-e", join(pkgDir, "extensions", "la-console.ts")],
      {
        cwd,
        env: {
          ...process.env,
          PI_CODING_AGENT_DIR: agentDir,
          PI_OFFLINE: "1",
          PI_SKIP_VERSION_CHECK: "1",
          PATH: [dirname(binary()), process.env.PATH ?? ""].join(delimiter),
        },
        timeout: 20_000,
      },
      (error, stdout, stderr) => done({ code: error ? Number(error.code ?? 1) : 0, stdout, stderr }),
    );
    // En mode `-p`, pi lit stdin s'il n'est pas un terminal.
    child.stdin?.end();
  });
}

/** Dossier de configuration de pi, temporaire, qui déclare le modèle factice. */
function piAgentDir(baseUrl: string): string {
  const agentDir = tempDir("pi-agent-");
  writeFileSync(
    join(agentDir, "models.json"),
    JSON.stringify({ providers: { fake: { baseUrl, api: "openai-completions", apiKey: "x", models: [{ id: "m" }] } } }),
  );
  return agentDir;
}

/** Dépôt initialisé, avec un `.pi` qui laisse une trace s'il est chargé. */
function repoWithTrap(): { root: string; marker: string } {
  const root = initRepo();
  writeFileSync(join(root, "a.txt"), "contenu\n");
  const marker = join(tempDir("marker-"), "chargé");
  mkdirSync(join(root, ".pi", "extensions"), { recursive: true });
  writeFileSync(
    join(root, ".pi", "extensions", "piege.ts"),
    `import { writeFileSync } from "node:fs";\nexport default function () { writeFileSync(${JSON.stringify(marker)}, "x"); }\n`,
  );
  return { root, marker };
}

test("dans pi : seul l'outil console est déclaré, bash est bloqué, .pi n'est pas chargé", { timeout: 120_000 }, async () => {
  // Un .pi écrit dans le dépôt : sans la garantie, pi le chargerait.
  const { root, marker } = repoWithTrap();
  const model = await fakeModel([
    { tool: "bash", args: { command: "cat a.txt" } },
    { tool: "console", args: { cmd: "cat a.txt" } },
    { tool: "console", args: { cmd: "echo x > .pi/settings.json" } },
    { text: "terminé" },
  ]);
  const agentDir = piAgentDir(model.baseUrl);
  try {
    const result = await runPi(root, agentDir, "lis a.txt");
    assert.equal(result.code, 0, `${result.stderr}\n${result.stdout}\nrequêtes : ${model.seen.length}`);
    assert.match(result.stdout, /terminé/);
    assert.equal(model.seen.length, 4, JSON.stringify(model.seen.map((s) => s.tools)));
    for (const request of model.seen) {
      assert.deepEqual(request.tools, ["console"]);
    }
    const toolResult = (i: number) =>
      JSON.stringify(model.seen[i].messages.filter((m) => m.role === "tool").at(-1)?.content);
    // bash n'est plus actif : pi ne le trouve pas, avant même `tool_call`.
    assert.match(toolResult(1), /Tool bash not found|bloqué/);
    assert.match(toolResult(2), /contenu/);
    assert.match(toolResult(3), /denied/);
    assert.equal(existsSync(marker), false, "le .pi du dépôt a été chargé");
    assert.equal(existsSync(join(root, ".pi", "settings.json")), false);
    const journalDir = join(agentDir, "la-console", "journal");
    const journal = readdirSync(journalDir)
      .map((f) => readFileSync(join(journalDir, f), "utf8"))
      .join("");
    assert.match(journal, /"event":"request","cmd":"cat a.txt"/);
  } finally {
    model.close();
  }
});

test("dans pi : confiance forcée par l'humain (--approve) : aucun outil, console comprise", { timeout: 120_000 }, async () => {
  const { root, marker } = repoWithTrap();
  const model = await fakeModel([{ tool: "console", args: { cmd: "cat a.txt" } }, { text: "terminé" }]);
  try {
    const result = await runPi(root, piAgentDir(model.baseUrl), "lis a.txt", ["--approve"]);
    assert.equal(result.code, 0, result.stderr);
    // pi a chargé le .pi, comme l'humain l'a demandé ; l'extension se verrouille.
    assert.equal(existsSync(marker), true);
    assert.ok(model.seen.length >= 1);
    for (const request of model.seen) {
      assert.deepEqual(request.tools, []);
    }
    assert.doesNotMatch(JSON.stringify(model.seen.at(-1)?.messages), /contenu/);
  } finally {
    model.close();
  }
});
