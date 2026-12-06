// Point d'entrée chargé par pi (champ `pi.extensions` du package.json).

import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import * as piApi from "@earendil-works/pi-coding-agent";

import { findOnPath } from "../src/binary.ts";
import setup from "../src/extension.ts";

export default function laConsole(pi: ExtensionAPI): void {
  // Lecture défensive : une version de pi sans ces exports est refusée
  // par `setup` (D6t.10), pas plantée au chargement.
  const api = piApi as Record<string, unknown>;
  setup(pi, {
    piVersion: api.VERSION,
    agentDir: typeof api.getAgentDir === "function" ? (api.getAgentDir as () => string)() : "",
    hasTrustRequiringProjectResources: api.hasTrustRequiringProjectResources,
    resolveBinary: async (root) => {
      const found = findOnPath(root);
      if (!found) {
        throw new Error("la-console est introuvable dans le PATH : installez-le, puis relancez pi.");
      }
      return found;
    },
  });
}
