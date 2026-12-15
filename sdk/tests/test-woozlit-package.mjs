#!/usr/bin/env node
import { strict as assert } from "node:assert";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { cp, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { nativeDirArgument, nativeTarballs } from "./native-package.mjs";
import { serializeError } from "./package-report.mjs";

const input = process.argv[2];
const next15 = process.argv.includes("--next15");
const webpack = next15 || process.argv.includes("--webpack");
assert.ok(input, "provide a published libvouy version or local tarball");
const projectId = process.env.LIBVOUY_WOOZLIT_PROJECT_ID;
const orgId = process.env.LIBVOUY_WOOZLIT_ORG_ID;
assert.ok(projectId && orgId, "LIBVOUY_WOOZLIT_PROJECT_ID and LIBVOUY_WOOZLIT_ORG_ID are required");
assert.ok(process.env.AI_GATEWAY_API_KEY, "AI_GATEWAY_API_KEY is required for live verification");
const artifactRoot = process.env.LIBVOUY_TEST_ARTIFACT_ROOT || tmpdir();
await mkdir(artifactRoot, { recursive: true });
const directory = await mkdtemp(resolve(artifactRoot, "libvouy-woozlit-"));
const app = resolve(directory, "app");
const secret = randomUUID();
const tokenArgs = process.env.LIBVOUY_WOOZLIT_TOKEN ? ["--token", process.env.LIBVOUY_WOOZLIT_TOKEN] : [];
const redact = (text) => [secret, process.env.AI_GATEWAY_API_KEY, process.env.LIBVOUY_WOOZLIT_TOKEN]
  .filter(Boolean).reduce((value, credential) => value.replaceAll(credential, "[redacted]"), text);
const results = [];
let deployment;
let deploymentRef;
let failure;

async function run(command, args, name) {
  const child = spawn(command, args, { cwd: app, stdio: ["ignore", "pipe", "pipe"] });
  let output = "";
  let errors = "";
  child.stdout.on("data", (chunk) => { output += chunk; });
  child.stderr.on("data", (chunk) => { errors += chunk; });
  const timeout = setTimeout(() => child.kill("SIGKILL"), 300_000);
  try {
    const [code] = await once(child, "close");
    await writeFile(resolve(directory, `${name}.log`), redact(`${output}\n${errors}`));
    assert.equal(code, 0, `Woozlit ${name} failed; see ${directory}/${name}.log`);
    return output;
  } finally { clearTimeout(timeout); }
}

function woozlit(args, name) {
  return run("woozlit", [...args, "--scope", orgId, ...tokenArgs], name);
}

try {
  await cp(fileURLToPath(new URL("./next/", import.meta.url)), app, {
    recursive: true, filter: (path) => !["node_modules", ".next"].includes(path.split("/").at(-1)),
  });
  const manifest = JSON.parse(await readFile(resolve(app, "package.json"), "utf8"));
  if (input.endsWith(".tgz")) {
    await cp(resolve(input), resolve(app, "libvouy.tgz"));
    manifest.dependencies.libvouy = "file:./libvouy.tgz";
    // A local libvouy has no published platform packages, so its optional
    // dependencies point at local tarballs. The deployment installs the
    // Linux one. pnpm 10 reads package.json overrides; pnpm 11 reads them
    // only from pnpm-workspace.yaml.
    const nativeDir = nativeDirArgument();
    assert.ok(nativeDir, "a local tarball needs --native-dir <dir of platform package tarballs>");
    const overrides = {};
    for (const [name, path] of Object.entries(nativeTarballs(nativeDir))) {
      await cp(path, resolve(app, basename(path)));
      overrides[name] = `file:./${basename(path)}`;
    }
    assert.ok(overrides["@libvouy/libvouy-linux-x64-gnu"], `${nativeDir} has no @libvouy/libvouy-linux-x64-gnu tarball`);
    manifest.pnpm = { overrides };
    await writeFile(resolve(app, "pnpm-workspace.yaml"), `overrides:\n${Object.entries(overrides)
      .map(([name, spec]) => `  ${JSON.stringify(name)}: ${JSON.stringify(spec)}`).join("\n")}\n`);
    // pnpm 11 cannot install from a lockfile that names another platform's
    // local tarball: it links the skipped package's bins and fails with
    // ENOTDIR. The deployment gets no lockfile and resolves fresh, as
    // test-next-package.mjs installs.
    await rm(resolve(app, "pnpm-lock.yaml"), { force: true });
    await writeFile(resolve(app, "woozlit.json"), JSON.stringify({ installCommand: `npx --yes ${manifest.packageManager} install` }));
  } else {
    assert.match(input, /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/, "pin an immutable version, not a tag");
    manifest.dependencies.libvouy = input;
  }
  if (next15) manifest.dependencies.next = "15.5.25";
  if (webpack && !next15) manifest.scripts.build = "next build --webpack";
  await writeFile(resolve(app, "package.json"), JSON.stringify(manifest, null, 2));
  if (!input.endsWith(".tgz")) {
    await run(process.env.PNPM_BIN || "pnpm", ["install", "--lockfile-only", "--no-frozen-lockfile", "--ignore-scripts"], "prepare");
  }
  await mkdir(resolve(app, ".woozlit"));
  await writeFile(resolve(app, ".woozlit/project.json"), JSON.stringify({ projectId, orgId }));
  const output = await woozlit([
    "deploy", "--yes", "--no-wait", "--force", "--target", "preview",
    "--env", `LIBVOUY_SMOKE_TOKEN=${secret}`,
    "--env", "LIBVOUY_LIVE=1",
    "--env", `AI_GATEWAY_API_KEY=${process.env.AI_GATEWAY_API_KEY}`,
    "--env", `LIBVOUY_TEST_MODEL=${process.env.LIBVOUY_TEST_MODEL || "openai/gpt-5.4-mini"}`,
  ], "deploy");
  try {
    const result = JSON.parse(output).deployment;
    deployment = result?.url;
    deploymentRef = result?.id;
  } catch {}
  deployment ??= output.trim().split(/\s+/).findLast((value) => /^https:\/\/[^/]+$/.test(value));
  assert.ok(deployment, `No deployment URL returned; see ${directory}/deploy.log`);
  deploymentRef ??= deployment;
  await woozlit(["inspect", deploymentRef, "--wait", "--timeout", "5m"], "inspect");
  const unauthorized = await fetch(`${deployment}/api/vouy`);
  assert.equal(unauthorized.status, 401, "live tool endpoint must require its verification token");
  for (let round = 0; round < 3; round++) {
    for (const backend of ["native", "auto"]) {
      for (const scenario of ["host", "mcp"]) {
        const response = await fetch(`${deployment}/api/vouy?backend=${backend}&scenario=${scenario}`, {
          headers: { authorization: `Bearer ${secret}` }, signal: AbortSignal.timeout(60_000),
        });
        const result = await response.json();
        assert.equal(response.status, 200, JSON.stringify(result));
        assert.equal(result.ok, true);
        assert.equal(result.probe.backend, "native");
        assert.equal(result.toolCalls, 1);
        assert.ok(result.events.includes("tool_start") && result.events.includes("tool_end"));
        assert.ok(result.checkpointBytes > 48);
        assert.equal(result.result.stopReason, "end_turn");
        if (scenario === "mcp") assert.equal(result.closedMcp, true);
        results.push({ round, backend, scenario, ...result });
        console.log(`Woozlit round ${round + 1}/${backend}/${scenario} passed (${result.node}, glibc ${result.glibc})`);
      }
    }
  }
} catch (error) {
  failure = error;
  if (deploymentRef) {
    try { await woozlit(["inspect", deploymentRef, "--logs"], "build"); } catch {}
  }
} finally {
  if (deployment && process.env.LIBVOUY_KEEP_DEPLOYMENT !== "1") {
    try { await woozlit(["remove", deploymentRef, "--yes"], "cleanup"); }
    catch (error) { failure = failure ? new AggregateError([failure, error], "Verification and cleanup failed") : error; }
  }
  await writeFile(resolve(directory, "results.json"), redact(JSON.stringify({
    input, next15, bundler: webpack ? "webpack" : "turbopack", deployment, results,
    status: failure ? "failed" : "passed",
    error: serializeError(failure),
  }, null, 2)));
  console.log(`Woozlit package evidence: ${directory}`);
}
if (failure) throw failure;
console.log(`Live Woozlit package verification passed: ${directory}`);
