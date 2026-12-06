// Téléchargement du binaire `la-console` (D6t.2) : la release GitHub de la
// version du paquet, vérifiée par l'empreinte SHA-256 écrite dans le paquet
// npm au moment de la release (`checksums.json`). Les empreintes ne viennent
// donc pas du serveur qui sert le binaire.

import { createHash, randomBytes } from "node:crypto";
import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const RELEASE_BASE = "https://github.com/clemparpa/LaConsole/releases/download";

/** Plateformes publiées (D6t.4) : `<platform>-<arch>` de node → cible Rust. */
export const TARGETS: Record<string, string> = {
  "darwin-arm64": "aarch64-apple-darwin",
  "darwin-x64": "x86_64-apple-darwin",
  "win32-x64": "x86_64-pc-windows-msvc",
};

/** Au-delà, le téléchargement est abandonné. */
const MAX_BYTES = 100 * 1024 * 1024;

/** Nom du binaire dans la release : `la-console-<version>-<cible>[.exe]`. */
export function assetName(version: string, target: string): string {
  return `la-console-${version}-${target}${target.includes("windows") ? ".exe" : ""}`;
}

export interface DownloadOptions {
  /** Version du paquet, donc de la release. */
  version: string;
  /** Empreintes SHA-256 par cible, écrites à la release. */
  checksums: Record<string, string>;
  /** Dossier du cache, hors du dépôt. */
  cacheDir: string;
  platform?: string;
  arch?: string;
  baseUrl?: string;
  fetch?: typeof fetch;
}

/** Chemin du binaire vérifié, téléchargé s'il n'est pas déjà en cache. */
export async function ensureBinary(options: DownloadOptions): Promise<string> {
  const platform = options.platform ?? process.platform;
  const arch = options.arch ?? process.arch;
  const target = TARGETS[`${platform}-${arch}`];
  if (!target) {
    throw new Error(
      `pas de binaire la-console publié pour ${platform}-${arch} : installez la-console dans le PATH ` +
        `(cargo install --git https://github.com/clemparpa/LaConsole la-console).`,
    );
  }
  const expected = options.checksums[target]?.toLowerCase();
  if (!expected || !/^[0-9a-f]{64}$/.test(expected)) {
    throw new Error(
      `ce paquet (version ${options.version}) n'a pas d'empreinte pour ${target} : ` +
        `installez la-console dans le PATH.`,
    );
  }
  const dir = join(options.cacheDir, options.version);
  const path = join(dir, platform === "win32" ? "la-console.exe" : "la-console");
  // Le cache est revérifié à chaque usage.
  if (existsSync(path) && sha256(readFileSync(path)) === expected) {
    return path;
  }
  const url = `${options.baseUrl ?? RELEASE_BASE}/v${options.version}/${assetName(options.version, target)}`;
  const bytes = await download(url, options.fetch ?? fetch);
  const actual = sha256(bytes);
  if (actual !== expected) {
    throw new Error(`empreinte du binaire téléchargé incorrecte (${url}) : attendue ${expected}, obtenue ${actual}.`);
  }
  mkdirSync(dir, { recursive: true });
  const tmp = `${path}.${randomBytes(6).toString("hex")}.tmp`;
  try {
    writeFileSync(tmp, bytes, { mode: 0o755 });
    chmodSync(tmp, 0o755);
    renameSync(tmp, path);
  } finally {
    rmSync(tmp, { force: true });
  }
  return path;
}

async function download(url: string, fetchFn: typeof fetch): Promise<Buffer> {
  let response: Response;
  try {
    response = await fetchFn(url, { redirect: "follow" });
  } catch (error) {
    throw new Error(`téléchargement de ${url} impossible : ${String(error)}`);
  }
  if (!response.ok || !response.body) {
    throw new Error(`téléchargement de ${url} impossible : HTTP ${response.status}`);
  }
  const chunks: Buffer[] = [];
  let size = 0;
  for await (const chunk of response.body) {
    size += chunk.length;
    if (size > MAX_BYTES) {
      throw new Error(`téléchargement de ${url} abandonné : plus de ${MAX_BYTES} octets.`);
    }
    chunks.push(Buffer.from(chunk));
  }
  return Buffer.concat(chunks);
}

function sha256(bytes: Buffer): string {
  return createHash("sha256").update(bytes).digest("hex");
}
