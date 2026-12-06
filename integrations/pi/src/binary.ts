// Où trouver le binaire `la-console` (D6t.2) : dans le PATH s'il y est.

import { statSync } from "node:fs";
import { delimiter, isAbsolute, join, relative } from "node:path";

const NAME = "la-console";

/**
 * Premier `la-console` exécutable du PATH. Les entrées relatives du PATH
 * (`.`, vide) et tout candidat situé sous `root` sont ignorés : un fichier
 * écrit dans le dépôt par l'agent ne doit jamais être pris pour le binaire.
 */
export function findOnPath(
  root: string,
  env: NodeJS.ProcessEnv = process.env,
  platform: NodeJS.Platform = process.platform,
): string | undefined {
  const dirs = (env.PATH ?? env.Path ?? "").split(delimiter);
  // Sous Windows, seulement `.exe` : un `.cmd` passerait par un shell.
  const file = platform === "win32" ? `${NAME}.exe` : NAME;
  for (const dir of dirs) {
    if (!dir || !isAbsolute(dir) || isInside(root, dir)) {
      continue;
    }
    const candidate = join(dir, file);
    if (isExecutableFile(candidate, platform)) {
      return candidate;
    }
  }
  return undefined;
}

function isInside(root: string, path: string): boolean {
  const rel = relative(root, path);
  return rel === "" || (!rel.startsWith("..") && !isAbsolute(rel));
}

function isExecutableFile(path: string, platform: NodeJS.Platform): boolean {
  try {
    const stat = statSync(path);
    return stat.isFile() && (platform === "win32" || (stat.mode & 0o111) !== 0);
  } catch {
    return false;
  }
}
