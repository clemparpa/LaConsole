// Point d'entrée chargé par pi (champ `pi.extensions` du package.json).

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import * as piApi from "@earendil-works/pi-coding-agent";

import { findOnPath } from "../src/binary.ts";
import { ensureBinary } from "../src/download.ts";
import setup from "../src/extension.ts";

const packageDir = dirname(dirname(fileURLToPath(import.meta.url)));

function readJson(name: string): Record<string, unknown> {
  return JSON.parse(readFileSync(join(packageDir, name), "utf8")) as Record<string, unknown>;
}

export default function laConsole(pi: ExtensionAPI): void {
  // Lecture défensive : une version de pi sans ces exports est refusée
  // par `setup` (D6t.10), pas plantée au chargement.
  const api = piApi as Record<string, unknown>;
  const agentDir = typeof api.getAgentDir === "function" ? (api.getAgentDir as () => string)() : "";
  setup(pi, {
    piVersion: api.VERSION,
    agentDir,
    hasTrustRequiringProjectResources: api.hasTrustRequiringProjectResources,
    // D6t.2 : le PATH d'abord, sinon la release de même version que le paquet.
    resolveBinary: async (root) =>
      findOnPath(root) ??
      ensureBinary({
        version: String(readJson("package.json").version),
        checksums: readJson("checksums.json") as Record<string, string>,
        cacheDir: join(agentDir, "la-console", "bin"),
      }),
  });
}
