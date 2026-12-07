import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { test } from "node:test";

import { assetName, ensureBinary, TARGETS } from "../src/download.ts";
import { binary, tempDir } from "./helpers.ts";

const VERSION = "9.8.7";
const platform = process.platform === "win32" ? "win32" : "darwin";
const arch = process.platform === "win32" ? "x64" : "arm64";
const target = TARGETS[`${platform}-${arch}`];

/** Sert `files` (chemin → contenu) ; `/redirect/…` renvoie vers `/…`. */
async function server(files: Record<string, Buffer>) {
  const hits: string[] = [];
  const srv = createServer((req, res) => {
    const url = req.url ?? "";
    hits.push(url);
    if (url.startsWith("/redirect/")) {
      res.writeHead(302, { location: url.slice("/redirect".length) });
      res.end();
      return;
    }
    const body = files[url];
    if (!body) {
      res.writeHead(404);
      res.end();
      return;
    }
    res.writeHead(200);
    res.end(body);
  });
  await new Promise<void>((done) => srv.listen(0, "127.0.0.1", done));
  const { port } = srv.address() as AddressInfo;
  return { hits, base: `http://127.0.0.1:${port}`, close: () => srv.close() };
}

const sha256 = (b: Buffer) => createHash("sha256").update(b).digest("hex");

test("télécharge la release de la version, vérifie l'empreinte, puis sert le cache", async () => {
  const bytes = readFileSync(binary());
  const path = `/v${VERSION}/${assetName(VERSION, target)}`;
  const srv = await server({ [path]: bytes });
  const cacheDir = tempDir("cache-");
  const options = {
    version: VERSION,
    checksums: { [target]: sha256(bytes).toUpperCase() },
    cacheDir,
    platform,
    arch,
    baseUrl: `${srv.base}/redirect`,
  };
  try {
    const got = await ensureBinary(options);
    assert.equal(got, join(cacheDir, VERSION, platform === "win32" ? "la-console.exe" : "la-console"));
    assert.equal(sha256(readFileSync(got)), sha256(bytes));
    if (process.platform !== "win32") {
      assert.ok((statSync(got).mode & 0o111) !== 0, "binaire non exécutable");
      assert.match(execFileSync(got, ["--version"], { encoding: "utf8" }), /^la-console /);
    }
    assert.equal(await ensureBinary(options), got);
    assert.equal(srv.hits.filter((h) => h.endsWith(assetName(VERSION, target))).length, 2, "redirection + fichier, une fois");
    // Un cache altéré est retéléchargé.
    writeFileSync(got, "altéré");
    assert.equal(await ensureBinary(options), got);
    assert.equal(sha256(readFileSync(got)), sha256(bytes));
  } finally {
    srv.close();
  }
});

test("une empreinte fausse : refus, rien dans le cache", async () => {
  const path = `/v${VERSION}/${assetName(VERSION, target)}`;
  const srv = await server({ [path]: Buffer.from("pas le bon binaire") });
  const cacheDir = tempDir("cache-");
  try {
    await assert.rejects(
      ensureBinary({ version: VERSION, checksums: { [target]: "0".repeat(64) }, cacheDir, platform, arch, baseUrl: srv.base }),
      /empreinte du binaire téléchargé incorrecte/,
    );
    assert.equal(existsSync(join(cacheDir, VERSION)) ? readdirSync(join(cacheDir, VERSION)).length : 0, 0);
  } finally {
    srv.close();
  }
});

test("sans empreinte, plateforme non publiée, ou HTTP en échec : refus explicite, sans réseau inutile", async () => {
  const srv = await server({});
  const base = { version: VERSION, cacheDir: tempDir("cache-"), baseUrl: srv.base };
  try {
    await assert.rejects(ensureBinary({ ...base, checksums: {}, platform, arch }), /n'a pas d'empreinte/);
    await assert.rejects(ensureBinary({ ...base, checksums: { [target]: "zz" }, platform, arch }), /n'a pas d'empreinte/);
    await assert.rejects(
      ensureBinary({ ...base, checksums: { [target]: "0".repeat(64) }, platform: "linux", arch: "x64" }),
      /pas de binaire la-console publié pour linux-x64/,
    );
    assert.equal(srv.hits.length, 0);
    await assert.rejects(ensureBinary({ ...base, checksums: { [target]: "0".repeat(64) }, platform, arch }), /HTTP 404/);
  } finally {
    srv.close();
  }
});

test("les noms des binaires publiés", () => {
  assert.deepEqual(
    Object.values(TARGETS).map((t) => assetName("0.1.0", t)),
    [
      "la-console-0.1.0-aarch64-apple-darwin",
      "la-console-0.1.0-x86_64-apple-darwin",
      "la-console-0.1.0-x86_64-pc-windows-msvc.exe",
    ],
  );
});

test("le paquet est publié sans empreinte dans le dépôt : elles sont écrites à la release", () => {
  const checksums = JSON.parse(readFileSync(join(import.meta.dirname, "..", "checksums.json"), "utf8"));
  assert.deepEqual(checksums, {});
});

test("scripts/checksums.ts : une empreinte par plateforme publiée, refus s'il en manque une", async () => {
  const { checksums } = await import("../scripts/checksums.ts");
  const dir = tempDir("release-");
  for (const t of Object.values(TARGETS)) {
    writeFileSync(join(dir, assetName("1.2.3", t)), t);
  }
  const sums = checksums(dir, "1.2.3");
  assert.deepEqual(Object.keys(sums), Object.values(TARGETS));
  assert.equal(sums["x86_64-pc-windows-msvc"], sha256(Buffer.from("x86_64-pc-windows-msvc")));
  assert.throws(() => checksums(dir, "1.2.4"), /ENOENT/);
});
