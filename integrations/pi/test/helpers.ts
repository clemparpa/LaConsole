// Outils communs des tests : binaire compilé, dépôt temporaire, dossier de
// configuration de la console isolé (jamais la vraie configuration).

import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, realpathSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const repoRoot = resolve(import.meta.dirname, "..", "..", "..");

process.env.LA_CONSOLE_CONFIG_DIR = mkdtempSync(join(tmpdir(), "la-console-config-"));

/** Binaire compilé par `cargo build` ; `LA_CONSOLE_BIN` le remplace. */
export function binary(): string {
  const exe = process.platform === "win32" ? "la-console.exe" : "la-console";
  const path = process.env.LA_CONSOLE_BIN ?? join(repoRoot, "target", "debug", exe);
  if (!existsSync(path)) {
    throw new Error(`${path} absent : lancez « cargo build » à la racine du dépôt`);
  }
  return path;
}

export function tempDir(prefix: string): string {
  return realpathSync(mkdtempSync(join(tmpdir(), prefix)));
}

/** Dépôt temporaire avec son `la-console.toml`. */
export function initRepo(): string {
  const root = tempDir("la-console-repo-");
  execFileSync(binary(), ["init", "--root", root], { stdio: "ignore" });
  return root;
}

export function cargoVersion(): string {
  const toml = execFileSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], {
    cwd: repoRoot,
    encoding: "utf8",
  });
  const meta = JSON.parse(toml) as { packages: { name: string; version: string }[] };
  const crate = meta.packages.find((p) => p.name === "la-console");
  if (!crate) {
    throw new Error("crate la-console introuvable");
  }
  return crate.version;
}
