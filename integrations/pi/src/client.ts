// Client du processus `la-console` d'une session pi (D6t.7) : une requête
// JSON par ligne sur stdin, une réponse par ligne sur stdout. Les requêtes
// passent une par une ; le processus est relancé s'il s'est arrêté.

import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { createInterface } from "node:readline";

/** Réponse de la console (voir `docs/README.md`, « Lancement et protocole »). */
export interface ConsoleResponse {
  ok: boolean;
  code: number;
  stdout: string;
  stderr: string;
  truncated: boolean;
  kind?: string;
}

/** Échec du processus lui-même, pas d'une commande. */
export class ConsoleError extends Error {}

export interface ClientOptions {
  /** Chemin du binaire `la-console`. */
  binary: string;
  /** Racine du dépôt (`--root`). */
  root: string;
  /** Événements du cycle de vie, pour le journal. */
  onEvent?: (event: Record<string, unknown>) => void;
}

interface Pending {
  /** Processus qui doit répondre : la fin d'un ancien processus ne la rejette pas. */
  child: ChildProcessWithoutNullStreams;
  resolve: (line: string) => void;
  reject: (error: Error) => void;
}

/** Fin de stderr gardée pour expliquer un arrêt du processus. */
const STDERR_TAIL = 4096;

export class ConsoleClient {
  private child: ChildProcessWithoutNullStreams | undefined;
  private pending: Pending | undefined;
  private queue: Promise<unknown> = Promise.resolve();
  private readonly options: ClientOptions;

  constructor(options: ClientOptions) {
    this.options = options;
  }

  get root(): string {
    return this.options.root;
  }

  /** Lance `cmd` ; les appels concurrents attendent leur tour. */
  exec(cmd: string, signal?: AbortSignal): Promise<ConsoleResponse> {
    const run = this.queue.then(() => this.execNow(cmd, signal));
    this.queue = run.catch(() => undefined);
    return run;
  }

  /** Arrête le processus ; sans effet s'il ne tourne pas. */
  close(): void {
    const child = this.child;
    this.child = undefined;
    if (child) {
      child.stdin.end();
      child.kill();
    }
  }

  private async execNow(cmd: string, signal?: AbortSignal): Promise<ConsoleResponse> {
    if (signal?.aborted) {
      throw new ConsoleError("requête annulée");
    }
    const child = this.start();
    const line = await new Promise<string>((resolve, reject) => {
      const onAbort = () => {
        // La console ne sait pas interrompre une commande : on arrête le
        // processus, la requête suivante en relance un.
        this.pending = undefined;
        this.close();
        reject(new ConsoleError("requête annulée ; la console sera relancée"));
      };
      signal?.addEventListener("abort", onAbort, { once: true });
      const done = () => signal?.removeEventListener("abort", onAbort);
      this.pending = {
        child,
        resolve: (value) => {
          done();
          resolve(value);
        },
        reject: (error) => {
          done();
          reject(error);
        },
      };
      child.stdin.write(`${JSON.stringify({ op: "exec", cmd })}\n`);
    });
    return parse(line);
  }

  private start(): ChildProcessWithoutNullStreams {
    if (this.child) {
      return this.child;
    }
    const { binary, root } = this.options;
    const child = spawn(binary, ["--root", root], { stdio: "pipe", windowsHide: true });
    this.child = child;
    let stderrTail = "";
    let ended = false;
    this.options.onEvent?.({ event: "start", binary, root });
    child.stdin.on("error", () => {
      // Écriture vers un processus déjà arrêté : `exit` ou `error` le signale.
    });
    child.stderr.setEncoding("utf8");
    child.stderr.on("data", (chunk: string) => {
      stderrTail = (stderrTail + chunk).slice(-STDERR_TAIL);
    });
    const take = (): Pending | undefined => {
      const pending = this.pending?.child === child ? this.pending : undefined;
      if (pending) {
        this.pending = undefined;
      }
      return pending;
    };
    createInterface({ input: child.stdout }).on("line", (line) => {
      take()?.resolve(line);
    });
    const stopped = (reason: string) => {
      if (ended) {
        return;
      }
      ended = true;
      if (this.child === child) {
        this.child = undefined;
      }
      const message = stderrTail.trim() ? `${reason} : ${stderrTail.trim()}` : reason;
      this.options.onEvent?.({ event: "stop", reason: message });
      take()?.reject(new ConsoleError(message));
    };
    child.on("error", (error) => stopped(`lancement de ${binary} impossible (${error.message})`));
    child.on("exit", (code, sig) =>
      stopped(`la console s'est arrêtée (${sig ?? `code ${code}`})`),
    );
    return child;
  }
}

function parse(line: string): ConsoleResponse {
  let value: unknown;
  try {
    value = JSON.parse(line);
  } catch {
    throw new ConsoleError(`réponse illisible de la console : ${line.slice(0, 200)}`);
  }
  const r = value as Partial<ConsoleResponse> | null;
  if (
    !r ||
    typeof r.ok !== "boolean" ||
    typeof r.code !== "number" ||
    typeof r.stdout !== "string" ||
    typeof r.stderr !== "string"
  ) {
    throw new ConsoleError(`réponse inattendue de la console : ${line.slice(0, 200)}`);
  }
  return {
    ok: r.ok,
    code: r.code,
    stdout: r.stdout,
    stderr: r.stderr,
    truncated: r.truncated === true,
    ...(typeof r.kind === "string" ? { kind: r.kind } : {}),
  };
}

/** Texte rendu au modèle : la sortie telle quelle, puis l'état s'il y a lieu. */
export function formatResponse(r: ConsoleResponse): string {
  const parts: string[] = [];
  if (r.stdout) {
    parts.push(r.stdout.replace(/\n$/, ""));
  }
  if (r.stderr) {
    parts.push(`[stderr]\n${r.stderr.replace(/\n$/, "")}`);
  }
  if (r.truncated) {
    parts.push("[sortie tronquée]");
  }
  if (!r.ok) {
    parts.push(`[code ${r.code}${r.kind ? `, ${r.kind}` : ""}]`);
  }
  return parts.length > 0 ? parts.join("\n") : "(aucune sortie)";
}
