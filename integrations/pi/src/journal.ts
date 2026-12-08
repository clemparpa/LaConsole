// Journal d'une session pi (D6t.7) : requêtes, réponses et appels bloqués,
// une ligne JSON par événement, hors du dépôt, pour la relecture avec
// l'humain.

import { appendFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";

export class Journal {
  readonly path: string;
  private failed = false;
  private readonly onError: (message: string) => void;

  /** `dir` : dossier des journaux ; un fichier par session. */
  constructor(dir: string, sessionId: string, onError: (message: string) => void) {
    this.path = join(dir, `${sessionId.replace(/[^A-Za-z0-9._-]/g, "_")}.jsonl`);
    this.onError = onError;
  }

  write(entry: Record<string, unknown>): void {
    try {
      mkdirSync(dirname(this.path), { recursive: true });
      appendFileSync(this.path, `${JSON.stringify({ time: new Date().toISOString(), ...entry })}\n`);
    } catch (error) {
      // Le journal sert à la relecture : son échec ne bloque pas la session,
      // mais l'humain en est averti une fois.
      if (!this.failed) {
        this.failed = true;
        this.onError(`journal impossible à écrire (${this.path}) : ${String(error)}`);
      }
    }
  }
}
