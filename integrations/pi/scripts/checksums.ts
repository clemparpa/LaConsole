// Release (D6t.2, D6t.9) : écrit `checksums.json` à partir des binaires de
// la release, avant la publication npm. Échoue s'il manque une plateforme.
//
//   node scripts/checksums.ts <dossier des binaires> <version>

import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { assetName, TARGETS } from "../src/download.ts";

export function checksums(dir: string, version: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const target of Object.values(TARGETS)) {
    const bytes = readFileSync(join(dir, assetName(version, target)));
    out[target] = createHash("sha256").update(bytes).digest("hex");
  }
  return out;
}

if (process.argv[1] === import.meta.filename) {
  const [dir, version] = process.argv.slice(2);
  if (!dir || !version) {
    console.error("usage : node scripts/checksums.ts <dossier> <version>");
    process.exit(2);
  }
  const sums = checksums(dir, version);
  writeFileSync(join(import.meta.dirname, "..", "checksums.json"), `${JSON.stringify(sums, null, 2)}\n`);
  console.log(JSON.stringify(sums, null, 2));
}
