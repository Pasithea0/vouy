import { createHash } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";

const SITE = process.env.VOUY_SITE ?? "https://agents.vo.uy";
const root = new URL("..", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1");
const argv = process.argv.slice(2);
const flag = (name: string) => argv.includes(name);
const values = (name: string) => argv.flatMap((a, i) => (a === name && argv[i + 1] ? [argv[i + 1]] : []));
const out = values("--out")[0] ?? join(root, "site");
const upload = values("--upload")[0] ?? process.env.VOUY_SITE_DEST;

if (flag("--help")) {
  console.log(`bun run release [--cli] [--add FILE]... [--notes TEXT] [--out DIR] [--upload user@host:/path]

  --cli      build the vouy command for macOS and Linux (x86_64, aarch64) and Windows x86_64
  --add      include an app build made on another machine (VouySetup.exe, *.AppImage, Vouy.app or its zip)
  --notes    one line shown in the app's update row
  --upload   rsync the site folder to the server that serves ${SITE}`);
  process.exit(0);
}

const engineVersion = readFileSync(join(root, "src/version.zig"), "utf8").match(/version\s*=\s*"([^"]+)"/)?.[1];
const appVersion = readFileSync(join(root, "app/Cargo.toml"), "utf8").match(/^version\s*=\s*"([^"]+)"/m)?.[1];
if (!engineVersion || !appVersion) throw new Error("Could not read the engine or app version");
const version = engineVersion;
const dir = join(out, "files", version);
const appDir = join(out, "files", appVersion);
mkdirSync(dir, { recursive: true });
mkdirSync(appDir, { recursive: true });

function run(cmd: string[], cwd = root) {
  const p = Bun.spawnSync(cmd, { cwd, stdio: ["inherit", "inherit", "inherit"] });
  return p.exitCode === 0;
}

function sha256(file: string) {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

function place(src: string, name: string, destination = dir) {
  const dest = join(destination, name);
  if (src !== dest) copyFileSync(src, dest);
  writeFileSync(`${dest}.sha256`, `${sha256(dest)}  ${name}\n`);
  console.log(`  ${name}`);
}

function zipApp(app: string, name: string) {
  const dest = join(appDir, name);
  rmSync(dest, { force: true });
  if (!run(["ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", app, dest])) throw new Error(`Could not zip ${app}`);
  place(dest, name, appDir);
}

const hostArch = process.arch === "arm64" ? "aarch64" : "x86_64";

function addArtifact(file: string) {
  const name = basename(file);
  if (name.endsWith(".app") && process.platform === "darwin") return zipApp(file, `Vouy-macos-${hostArch}.zip`);
  if (/^Vouy-macos-(x86_64|aarch64)\.zip$/.test(name)) return place(file, name, appDir);
  const dmg = name.match(/^Vouy-macos-(arm64|aarch64|x86_64)\.dmg$/);
  if (dmg) return place(file, `Vouy-macos-${dmg[1] === "arm64" ? "aarch64" : dmg[1]}.dmg`, appDir);
  const image = name.match(/(x86_64|aarch64)\.AppImage$/);
  if (image) return place(file, `Vouy-linux-${image[1]}.AppImage`, appDir);
  if (/^Vouy-windows-(x86_64|aarch64)\.zip$/i.test(name)) return place(file, name, appDir);
  if (/setup.*\.exe$/i.test(name)) return place(file, "VouySetup-windows-x86_64.exe", appDir);
  console.warn(`  skipped ${file}: not a Vouy app build`);
}

console.log(`Release ${version} (app ${appVersion}) into ${dir}`);

if (flag("--cli")) {
  const targets: [string, string][] = [
    ["macos-aarch64", "aarch64-macos"],
    ["macos-x86_64", "x86_64-macos"],
    ["linux-x86_64", "x86_64-linux-musl"],
    ["linux-aarch64", "aarch64-linux-musl"],
    ["windows-x86_64", "x86_64-windows-gnu"],
  ];
  for (const [plat, triple] of targets) {
    const prefix = join(out, ".build", plat);
    rmSync(prefix, { recursive: true, force: true });
    console.log(`Building vouy for ${plat}`);
    if (!run(["zig", "build", `-Dtarget=${triple}`, "-Doptimize=ReleaseSafe", "--prefix", prefix])) {
      console.warn(`  could not build vouy for ${plat}, skipped`);
      continue;
    }
    const bin = join(prefix, "bin");
    if (plat.startsWith("windows")) {
      const name = `vouy-${plat}.zip`;
      rmSync(join(dir, name), { force: true });
      if (run(["zip", "-j", "-q", join(dir, name), join(bin, "vouy.exe")])) place(join(dir, name), name);
    } else {
      const name = `vouy-${plat}.tar.gz`;
      if (run(["tar", "-czf", join(dir, name), "-C", bin, "vouy"])) place(join(dir, name), name);
    }
  }
  rmSync(join(out, ".build"), { recursive: true, force: true });
}

const dist = join(root, "app/dist");
if (existsSync(dist)) {
  for (const name of readdirSync(dist)) {
    if (name === "Vouy.app" && process.platform === "darwin") addArtifact(join(dist, name));
    else if (/^Vouy-(x86_64|aarch64)\.AppImage$/.test(name) || /^Vouy-macos-.*\.dmg$/.test(name) || /^Vouy-windows-.*\.zip$/i.test(name) || /^VouySetup.*\.exe$/i.test(name)) addArtifact(join(dist, name));
  }
}
for (const file of values("--add")) {
  if (!existsSync(file)) throw new Error(`${file} does not exist`);
  addArtifact(file);
}

const icon = join(root, "app/assets/icon/vouy-full.png");
if (existsSync(icon)) copyFileSync(icon, join(out, "files", "vouy.png"));
writeFileSync(join(out, "files", "latest.txt"), `${version}\n`);
writeFileSync(join(out, "files", "app-latest.txt"), `${appVersion}\n`);

const files: Record<string, { url: string; sha256: string }> = {};
const apps: [string, string][] = [
  ["macos-aarch64", "Vouy-macos-aarch64.zip"],
  ["macos-x86_64", "Vouy-macos-x86_64.zip"],
  ["linux-x86_64", "Vouy-linux-x86_64.AppImage"],
  ["linux-aarch64", "Vouy-linux-aarch64.AppImage"],
  ["windows-x86_64-zip", "Vouy-windows-x86_64.zip"],
  ["windows-x86_64", "VouySetup-windows-x86_64.exe"],
  ["macos-aarch64-dmg", "Vouy-macos-aarch64.dmg"],
  ["macos-x86_64-dmg", "Vouy-macos-x86_64.dmg"],
];
for (const [plat, name] of apps) {
  const file = join(appDir, name);
  if (existsSync(file) && statSync(file).size > 0) files[plat] = { url: `${SITE}/files/${appVersion}/${name}`, sha256: sha256(file) };
}
const notes = values("--notes")[0] ?? "";
writeFileSync(join(out, "latest.json"), `${JSON.stringify({ version: appVersion, notes, files }, null, 2)}\n`);
console.log(`Wrote latest.json with ${Object.keys(files).join(", ") || "no app builds"}`);

if (upload) {
  console.log(`Uploading to ${upload}`);
  if (!run(["rsync", "-av", "--exclude", ".build", `${out}/`, upload])) process.exit(1);
}
