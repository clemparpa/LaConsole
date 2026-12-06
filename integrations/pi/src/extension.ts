// Extension pi de LaConsole : l'agent n'accède au dépôt que par la console.
//
// Enfermement (D6t.6) : seul l'outil `console` est actif ; tout autre appel
// d'outil est bloqué, appels imbriqués et MCP compris ; la confiance projet
// est refusée, pour qu'aucun `.pi/` du dépôt ne soit chargé. Si pi n'a pas
// les API nécessaires (D6t.10), ou si le projet a été rendu de confiance
// malgré tout, l'extension bloque tous les outils plutôt que de tourner sans
// enfermement.

import { execFile } from "node:child_process";
import { existsSync } from "node:fs";
import { isAbsolute, join } from "node:path";
import { promisify } from "node:util";

import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";

import { ConsoleClient, formatResponse } from "./client.ts";
import { Journal } from "./journal.ts";

export const TOOL_NAME = "console";
export const INIT_COMMAND = "la-console-init";
/** Première version de pi testée avec ces API (D6t.10). */
export const MIN_PI_VERSION = "1.1.0";
const CONFIG_FILE = "la-console.toml";

/** Ce que l'extension prend de pi et du système ; remplaçable en test. */
export interface Host {
  piVersion: unknown;
  agentDir: string;
  hasTrustRequiringProjectResources: unknown;
  /** Chemin du binaire `la-console` pour le dépôt `root`. */
  resolveBinary(root: string): Promise<string>;
}

const REQUIRED_API = ["on", "registerTool", "registerCommand", "getActiveTools", "setActiveTools", "getAllTools"] as const;

/** Raison de refuser de démarrer, ou `undefined` si pi convient. */
export function apiProblem(pi: ExtensionAPI, host: Host): string | undefined {
  const version = typeof host.piVersion === "string" ? host.piVersion : "inconnue";
  if (compareVersions(version, MIN_PI_VERSION) < 0) {
    return `LaConsole exige pi ${MIN_PI_VERSION} ou plus récent (version ${version}) : mettez pi à jour.`;
  }
  const api = pi as unknown as Record<string, unknown>;
  const missing: string[] = REQUIRED_API.filter((name) => typeof api[name] !== "function");
  if (typeof host.hasTrustRequiringProjectResources !== "function") {
    missing.push("hasTrustRequiringProjectResources");
  }
  // Le journal ne doit jamais tomber dans le dépôt.
  if (!isAbsolute(host.agentDir)) {
    missing.push("getAgentDir");
  }
  if (missing.length > 0) {
    return `LaConsole : API de pi absente (${missing.join(", ")}) ; l'enfermement est impossible.`;
  }
  return undefined;
}

/** Compare deux versions `a.b.c` ; une version illisible est la plus ancienne. */
export function compareVersions(a: string, b: string): number {
  const parse = (v: string) => {
    const m = /^(\d+)\.(\d+)\.(\d+)/.exec(v);
    return m ? [Number(m[1]), Number(m[2]), Number(m[3])] : undefined;
  };
  const x = parse(a);
  const y = parse(b);
  if (!x || !y) {
    return x ? 1 : y ? -1 : 0;
  }
  for (let i = 0; i < 3; i++) {
    if (x[i] !== y[i]) {
      return x[i] - y[i];
    }
  }
  return 0;
}

export default function setup(pi: ExtensionAPI, host: Host): void {
  const problem = apiProblem(pi, host);
  if (problem) {
    refuse(pi, problem);
    return;
  }
  const hasTrustRequiringResources = host.hasTrustRequiringProjectResources as (cwd: string) => boolean;

  let locked: string | undefined;
  let client: ConsoleClient | undefined;
  let journal: Journal | undefined;

  const closeClient = () => {
    client?.close();
    client = undefined;
  };
  const enforceTools = () => {
    const wanted = locked ? [] : [TOOL_NAME];
    const active = pi.getActiveTools();
    if (active.length !== wanted.length || active.some((name, i) => name !== wanted[i])) {
      pi.setActiveTools(wanted);
    }
  };

  // Une extension personnelle répond avant le dialogue de confiance de pi :
  // un `.pi/` du dépôt n'est jamais chargé.
  pi.on("project_trust", () => ({ trusted: "no" }));

  pi.on("tool_call", (event) => {
    if (event.toolName === TOOL_NAME && !locked) {
      return undefined;
    }
    journal?.write({
      event: "blocked",
      tool: event.toolName,
      nested: event.parentToolCallId !== undefined,
      input: event.input,
    });
    return {
      block: true,
      reason:
        locked ??
        `Outil « ${event.toolName} » bloqué : dans ce dépôt, l'agent n'agit que par l'outil « ${TOOL_NAME} » (LaConsole).`,
    };
  });

  pi.on("session_start", (event, ctx) => {
    closeClient();
    journal = new Journal(join(host.agentDir, "la-console", "journal"), ctx.sessionManager.getSessionId(), (message) =>
      ctx.ui.notify(message, "warning"),
    );
    locked =
      ctx.isProjectTrusted() && hasTrustRequiringResources(ctx.cwd)
        ? `LaConsole : ce projet est de confiance pour pi, qui a donc pu charger son dossier .pi ; ` +
          `tous les outils sont bloqués. Relancez pi avec --no-approve, ou retirez la confiance (/trust).`
        : undefined;
    enforceTools();
    const others = otherExtensions(pi);
    journal.write({ event: "session_start", reason: event.reason, cwd: ctx.cwd, others, locked });
    if (locked) {
      ctx.ui.notify(locked, "error");
    }
    if (others.length > 0) {
      ctx.ui.notify(
        `LaConsole : d'autres extensions sont chargées, hors de la garantie de la console ` +
          `(leurs outils restent bloqués) : ${others.join(", ")}`,
        "warning",
      );
    }
    if (!locked && !existsSync(join(ctx.cwd, CONFIG_FILE))) {
      ctx.ui.notify(`LaConsole : pas de ${CONFIG_FILE} ici ; tapez /${INIT_COMMAND} pour initialiser ce dépôt.`, "info");
    }
  });

  // Un outil activé en cours de session (MCP, /tools…) est retiré avant
  // chaque requête au modèle ; `tool_call` le bloquerait de toute façon.
  pi.on("before_agent_start", () => {
    enforceTools();
  });
  pi.on("mcp_servers_change", () => {
    enforceTools();
  });

  pi.on("session_shutdown", () => {
    closeClient();
  });

  pi.registerTool({
    name: TOOL_NAME,
    label: "LaConsole",
    description:
      "Run one command line in LaConsole, a confined shell whose root `/` is the repository. " +
      "It is the only way to read, search, edit or test the repository. Run `help` to list " +
      "the available commands and their syntax; `help <command>` for one command. Pipes, " +
      "`&&`, `||`, `;`, redirections and here-documents are supported; variables and command " +
      "substitution are not. Commands approved by the human run with `trusted <name>`.",
    promptSnippet: "Run a command in the confined repository console (LaConsole)",
    promptGuidelines: [
      "Use the console tool for every action on the repository: there is no other file or shell tool.",
      "When a command is denied, read the reason and adapt; do not try to work around the console.",
    ],
    parameters: Type.Object({
      cmd: Type.String({ description: "The command line to run, for example `ls src` or `help`." }),
    }),
    executionMode: "sequential",
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      if (locked) {
        throw new Error(locked);
      }
      const root = ctx.cwd;
      if (!existsSync(join(root, CONFIG_FILE))) {
        throw new Error(
          `Ce dépôt n'a pas de ${CONFIG_FILE} : la console ne peut pas démarrer. Seul l'humain peut ` +
            `l'initialiser (commande /${INIT_COMMAND} dans pi, ou « la-console init --root ${root} »). ` +
            `Demande-le-lui.`,
        );
      }
      if (client?.root !== root) {
        closeClient();
        client = new ConsoleClient({
          binary: await host.resolveBinary(root),
          root,
          onEvent: (entry) => journal?.write(entry),
        });
      }
      journal?.write({ event: "request", cmd: params.cmd });
      try {
        const response = await client.exec(params.cmd, signal);
        journal?.write({ event: "response", response });
        return { content: [{ type: "text", text: formatResponse(response) }], details: response };
      } catch (error) {
        journal?.write({ event: "error", message: String(error) });
        throw error;
      }
    },
  });

  pi.registerCommand(INIT_COMMAND, {
    description: `Écrit le ${CONFIG_FILE} de base de ce dépôt (réservé à l'humain)`,
    handler: async (_args, ctx) => {
      await init(ctx, host, (entry) => journal?.write(entry));
    },
  });
}

/** `/la-console-init` : seul l'humain tape une commande ; l'agent n'y a pas accès. */
async function init(
  ctx: ExtensionContext,
  host: Host,
  log: (entry: Record<string, unknown>) => void,
): Promise<void> {
  const root = ctx.cwd;
  if (existsSync(join(root, CONFIG_FILE))) {
    ctx.ui.notify(`${CONFIG_FILE} existe déjà dans ${root}.`, "info");
    return;
  }
  if (ctx.hasUI && !(await ctx.ui.confirm("Initialiser LaConsole ?", `Écrire ${CONFIG_FILE} dans ${root}`))) {
    return;
  }
  try {
    const binary = await host.resolveBinary(root);
    const { stdout, stderr } = await promisify(execFile)(binary, ["init", "--root", root], { windowsHide: true });
    log({ event: "init", root });
    ctx.ui.notify(`${(stdout + stderr).trim() || `${CONFIG_FILE} écrit.`} Relisez-le avant de lancer l'agent.`, "info");
  } catch (error) {
    log({ event: "init_failed", root, message: String(error) });
    ctx.ui.notify(`Initialisation impossible : ${String(error)}`, "error");
  }
}

/** Sources des outils et commandes qui ne viennent ni de pi ni de LaConsole. */
function otherExtensions(pi: ExtensionAPI): string[] {
  const tools = pi.getAllTools();
  const ours = tools.find((tool) => tool.name === TOOL_NAME)?.sourceInfo.path;
  const paths = new Set<string>();
  for (const tool of tools) {
    paths.add(tool.sourceInfo.path);
  }
  for (const command of pi.getCommands?.() ?? []) {
    if (command.source === "extension") {
      paths.add(command.sourceInfo.path);
    }
  }
  return [...paths].filter((path) => path !== ours && !path.startsWith("builtin:")).sort();
}

/** pi ne convient pas : tout appel d'outil est bloqué, rien d'autre n'est enregistré. */
function refuse(pi: ExtensionAPI, problem: string): void {
  if (typeof pi.on !== "function") {
    throw new Error(problem);
  }
  pi.on("project_trust", () => ({ trusted: "no" }));
  pi.on("tool_call", () => ({ block: true, reason: problem }));
  pi.on("session_start", (_event, ctx) => {
    try {
      pi.setActiveTools([]);
    } catch {
      // API absente : `tool_call` bloque quand même.
    }
    ctx.ui.notify(problem, "error");
  });
}
