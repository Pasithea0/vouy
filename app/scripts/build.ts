import { createHash } from "node:crypto";
import { createWriteStream } from "node:fs";
import { mkdir, mkdtemp, readFile, readdir, rm, symlink, chmod, rename } from "node:fs/promises";
import { homedir, platform, arch } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { pipeline } from "node:stream/promises";

const appDir = fileURLToPath(new URL("..", import.meta.url)).replace(/\/$/, "");
const rootDir = join(appDir, "..");
const outputDir = join(appDir, "dist");
const zigVersion = "0.17.1";
async function run(args: string[], cwd = rootDir, allowFailure = false) {
  const child = Bun.spawn(args, { cwd, stdin: "inherit", stdout: "inherit", stderr: "inherit" });
  const code = await child.exited;
  if (code !== 0 && !allowFailure) throw new Error(`Command failed (${code}): ${args.join(" ")}`);
  return code;
}

async function has(command: string) {
  return (await run(["sh", "-lc", `command -v ${command} >/dev/null 2>&1`], rootDir, true)) === 0;
}

async function installLinuxPackages() {
  const osRelease = await readFile("/etc/os-release", "utf8").catch(() => "");
  const id = osRelease.match(/^ID=(?:"([^"]+)"|([^\n]+))/m)?.slice(1).find(Boolean) ?? "unknown";
  const like = osRelease.match(/^ID_LIKE=(?:"([^"]+)"|([^\n]+))/m)?.slice(1).find(Boolean) ?? "";
  const family = `${id} ${like}`;
  const packages: Record<string, string[]> = {
    apt: ["pkg-config", "cmake", "clang", "libxkbcommon-dev", "libxkbcommon-x11-dev", "libwayland-dev", "libvulkan-dev", "libx11-xcb-dev", "libxcb1-dev", "libfontconfig1-dev", "libfreetype6-dev", "libssl-dev", "libasound2-dev", "libfuse2", "tar", "xz-utils", "ca-certificates"],
    dnf: ["pkgconf-pkg-config", "cmake", "clang", "libxkbcommon-devel", "wayland-devel", "vulkan-loader-devel", "libX11-devel", "libxcb-devel", "fontconfig-devel", "freetype-devel", "openssl-devel", "alsa-lib-devel", "fuse-libs", "tar", "xz", "ca-certificates"],
    pacman: ["pkgconf", "cmake", "clang", "libxkbcommon", "wayland", "vulkan-headers", "vulkan-icd-loader", "libx11", "libxcb", "fontconfig", "freetype2", "openssl", "alsa-lib", "fuse2", "tar", "xz", "ca-certificates"],
    zypper: ["pkg-config", "cmake", "clang", "libxkbcommon-devel", "wayland-devel", "vulkan-devel", "libX11-devel", "libxcb-devel", "fontconfig-devel", "freetype2-devel", "libopenssl-devel", "alsa-devel", "libfuse2", "tar", "xz", "ca-certificates"],
  };
  const manager = family.includes("debian") || family.includes("ubuntu") ? "apt" : family.includes("fedora") || family.includes("rhel") || family.includes("centos") ? "dnf" : family.includes("arch") || family.includes("manjaro") ? "pacman" : family.includes("suse") ? "zypper" : "";
  if (!manager) throw new Error(`Unsupported Linux distribution '${id}'. Install the Linux packages listed in app/README.md, then rerun.`);
  const nativeLibraries = ["xkbcommon", "xkbcommon-x11", "wayland-client", "vulkan", "x11-xcb", "xcb", "fontconfig", "freetype2", "openssl", "alsa"];
  if (await has("pkg-config") && await run(["pkg-config", "--exists", ...nativeLibraries], rootDir, true) === 0 && await has("cmake") && await has("clang") && await has("tar") && await has("xz")) {
    console.log(`Detected Linux distribution: ${id} (${manager}). Required system build packages are already installed.`);
    return;
  }
  const installArgs: Record<string, string[]> = {
    apt: ["sudo", "apt-get", "install", "-y", ...packages.apt],
    dnf: ["sudo", "dnf", "install", "-y", ...packages.dnf],
    pacman: ["sudo", "pacman", "-S", "--needed", "--noconfirm", ...packages.pacman],
    zypper: ["sudo", "zypper", "--non-interactive", "install", ...packages.zypper],
  };
  console.log(`Detected Linux distribution: ${id} (${manager}). Installing required native build packages.`);
  await run(installArgs[manager]);
}

async function installRust() {
  if (await has("rustc") && await has("cargo")) return;
  console.log("Rust stable is missing. Installing it with the official rustup installer.");
  const response = await fetch("https://sh.rustup.rs");
  if (!response.ok) throw new Error(`Could not fetch rustup installer (${response.status}).`);
  const script = await response.text();
  await run(["sh", "-c", script, "rustup", "-y", "--default-toolchain", "stable", "--profile", "minimal"]);
  const cargoEnv = join(homedir(), ".cargo", "env");
  await run(["sh", "-lc", `source '${cargoEnv}' && rustup toolchain install stable`]);
  process.env.PATH = `${join(homedir(), ".cargo", "bin")}:${process.env.PATH}`;
}

async function installZig() {
  if (await has("zig")) {
    const version = await Bun.$`zig version`.text();
    if (version.trim() === zigVersion) return;
  }
  const keys: Record<string, string> = {
    "darwin-arm64": "aarch64-macos",
    "darwin-x64": "x86_64-macos",
    "linux-x64": "x86_64-linux",
    "linux-arm64": "aarch64-linux",
  };
  const key = keys[`${platform()}-${arch()}`];
  if (!key) throw new Error(`Automatic Zig setup is unsupported on ${platform()} ${arch()}. Install Zig ${zigVersion} manually.`);
  const indexResponse = await fetch("https://ziglang.org/download/index.json");
  if (!indexResponse.ok) throw new Error(`Could not read the official Zig download index (${indexResponse.status}).`);
  const index = await indexResponse.json() as Record<string, Record<string, { tarball: string; shasum: string }>>;
  const artifact = index[zigVersion]?.[key];
  if (!artifact) throw new Error(`Zig ${zigVersion} is not listed for ${key}. Install the matching Zig release manually.`);
  const cache = join(homedir(), ".cache", "vouy-build");
  await mkdir(cache, { recursive: true });
  const archive = join(cache, `zig-${zigVersion}.tar.xz`);
  const download = await fetch(artifact.tarball);
  if (!download.ok || !download.body) throw new Error(`Could not download Zig (${download.status}).`);
  await pipeline(download.body, createWriteStream(archive));
  const digest = createHash("sha256").update(await Bun.file(archive).arrayBuffer()).digest("hex");
  if (digest !== artifact.shasum) throw new Error("Zig download checksum mismatch. The archive was not installed.");
  const staging = await mkdtemp(join(cache, "zig-install-"));
  await run(["tar", "-xf", archive, "-C", staging]);
  const extractedName = (await readdir(staging)).find((name) => name.startsWith("zig-"));
  if (!extractedName) throw new Error("The Zig archive did not contain an expected release directory.");
  const extracted = join(staging, extractedName);
  const installDir = join(homedir(), ".local", "opt", `zig-${zigVersion}`);
  const binDir = join(homedir(), ".local", "bin");
  await mkdir(join(homedir(), ".local", "opt"), { recursive: true });
  await mkdir(binDir, { recursive: true });
  await rm(installDir, { recursive: true, force: true });
  await run(["mv", extracted, installDir]);
  await rm(join(binDir, "zig"), { force: true });
  await symlink(join(installDir, "zig"), join(binDir, "zig"));
  process.env.PATH = `${binDir}:${process.env.PATH}`;
  console.log(`Installed verified Zig ${zigVersion} to ${installDir}.`);
}

async function setup() {
  const os = platform();
  if (os === "linux") await installLinuxPackages();
  if (os !== "linux" && os !== "darwin") throw new Error(`Builds must run on macOS or Linux, not ${os}.`);
  await installRust();
  await installZig();
  if (!(await has("cargo")) || !(await has("zig"))) {
    throw new Error("Toolchain setup finished but cargo or zig is not available. Open a new terminal and rerun.");
  }
}

async function buildLinux() {
  if (platform() !== "linux") throw new Error("Run build:linux on the Linux machine that will run Vouy. Native Linux builds are not cross-compiled.");
  await setup();
  await run(["cargo", "build", "--release"], appDir);
  const archName = arch() === "arm64" ? "aarch64" : "x86_64";
  const appDirPath = join(outputDir, "AppDir");
  await rm(appDirPath, { recursive: true, force: true });
  await mkdir(join(appDirPath, "usr", "bin"), { recursive: true });
  await mkdir(join(appDirPath, "usr", "share", "icons", "hicolor", "512x512", "apps"), { recursive: true });
  const bundledBinary = join(appDirPath, "usr", "bin", "vouy");
  await Bun.write(bundledBinary, Bun.file(join(appDir, "target", "release", "vouy-app")));
  await chmod(bundledBinary, 0o755);
  await Bun.write(join(appDirPath, "vouy.png"), Bun.file(join(appDir, "assets", "icon", "AppIcon.png")));
  await Bun.write(join(appDirPath, "usr", "share", "icons", "hicolor", "512x512", "apps", "vouy.png"), Bun.file(join(appDir, "assets", "icon", "AppIcon.png")));
  await Bun.write(join(appDirPath, "uy.vo.app.desktop"), "[Desktop Entry]\nType=Application\nName=Vouy\nExec=vouy\nIcon=vouy\nCategories=Development;\nTerminal=false\n");
  // The AppImage filename is `vouy.AppImage`, whose basename is `vouy`.
  // The app uses that name to detect CLI invocation, so explicitly select
  // the desktop UI when launching from the AppImage.
  await Bun.write(join(appDirPath, "AppRun"), '#!/bin/sh\nHERE="$(dirname "$(readlink -f "$0")")"\nif [ "$#" -eq 0 ] || { [ "$#" -eq 1 ] && [ -z "$1" ]; }; then\n  exec "$HERE/usr/bin/vouy" --gui\nfi\nexec "$HERE/usr/bin/vouy" "$@"\n');
  await chmod(join(appDirPath, "AppRun"), 0o755);
  const tool = join(outputDir, "appimagetool-x86_64.AppImage");
  if (archName !== "x86_64") throw new Error(`The local AppImage packaging tool is x86_64-only. The native ARM64 binary is in ${join(appDir, "target", "release", "vouy-app")}; use the GitHub Linux workflow for ARM64 packaging.`);
  if (!(await Bun.file(tool).exists())) {
    await mkdir(outputDir, { recursive: true });
    const response = await fetch("https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage");
    if (!response.ok || !response.body) throw new Error(`Could not download AppImage tool (${response.status}).`);
    await pipeline(response.body, createWriteStream(tool));
    await chmod(tool, 0o755);
  }
  const image = join(outputDir, "Vouy-x86_64.AppImage");
  await run(["env", "APPIMAGE_EXTRACT_AND_RUN=1", `ARCH=${archName}`, tool, appDirPath, image], rootDir);
  console.log(`Linux AppImage: ${image}`);
  console.log(`Unbundled native binary: ${join(appDir, "target", "release", "vouy-app")}`);
  console.log("To install: bun run install:linux");
}

async function dispatchWindowsBuild() {
  if (!(await has("gh"))) throw new Error("GitHub CLI (gh) is required for a Windows build from Linux/macOS. Install gh and run gh auth login first.");
  await run(["gh", "auth", "status"]);
  const before = await Bun.$`gh run list --workflow build.yml --event workflow_dispatch --limit 20 --json databaseId`.quiet();
  const knownRuns = new Set((JSON.parse(before.stdout.toString()) as Array<{ databaseId: number }>).map((run) => run.databaseId));
  console.log("Starting the manual Windows build workflow on GitHub. This explicit command starts one build.");
  await run(["gh", "workflow", "run", "build.yml", "--ref", "main"]);
  let runId = "";
  let completed = false;
  for (let i = 0; i < 540; i++) {
    await Bun.sleep(5000);
    const result = await Bun.$`gh run list --workflow build.yml --event workflow_dispatch --limit 10 --json databaseId,status,conclusion`.quiet().nothrow();
    if (result.exitCode !== 0) continue;
    const runs = JSON.parse(result.stdout.toString()) as Array<{ databaseId: number; status: string; conclusion: string | null }>;
    const current = runs.find((run) => !knownRuns.has(run.databaseId));
    if (!current) continue;
    runId = String(current.databaseId);
    console.log(`Windows workflow ${runId}: ${current.status}${current.conclusion ? ` (${current.conclusion})` : ""}`);
    if (current.status === "completed") {
      if (current.conclusion !== "success") throw new Error(`Windows workflow failed. See: gh run view ${runId} --log-failed`);
      completed = true;
      break;
    }
  }
  if (!completed) throw new Error(runId ? `Windows build is still running. Check it with: gh run watch ${runId}` : "Could not find the newly dispatched run. Check `gh run list --workflow build.yml`.");
  await mkdir(join(outputDir, "windows"), { recursive: true });
  await run(["gh", "run", "download", runId, "--name", "Vouy-windows", "--dir", join(outputDir, "windows")]);
  console.log(`Windows artifacts downloaded to ${join(outputDir, "windows")}. Run VouySetup.exe to install.`);
}

async function installLinux() {
  if (platform() !== "linux") throw new Error("Install the Linux AppImage on Linux.");
  const image = join(outputDir, "Vouy-x86_64.AppImage");
  if (!(await Bun.file(image).exists())) throw new Error(`Missing ${image}. Run bun run build:linux first.`);
  const binDir = join(homedir(), ".local", "bin");
  const applications = join(homedir(), ".local", "share", "applications");
  const icons = join(homedir(), ".local", "share", "icons", "hicolor", "512x512", "apps");
  await Promise.all([mkdir(binDir, { recursive: true }), mkdir(applications, { recursive: true }), mkdir(icons, { recursive: true })]);
  const installed = join(binDir, "vouy.AppImage");
  const staged = `${installed}.new-${process.pid}`;
  try {
    await Bun.write(staged, Bun.file(image));
    await chmod(staged, 0o755);
    await rename(staged, installed);
  } catch (error) {
    await rm(staged, { force: true });
    throw error;
  }
  await rm(join(applications, "vouy.desktop"), { force: true });
  await Bun.write(join(applications, "uy.vo.app.desktop"), `[Desktop Entry]\nType=Application\nName=Vouy\nExec=${installed}\nIcon=${join(icons, "vouy.png")}\nCategories=Development;\nTerminal=false\n`);
  await Bun.write(join(icons, "vouy.png"), Bun.file(join(appDir, "assets", "icon", "AppIcon.png")));
  console.log(`Installed executable: ${installed}`);
  console.log(`Desktop entry: ${join(applications, "uy.vo.app.desktop")}`);
}

async function installWindows() {
  if (platform() !== "win32") throw new Error("Run install:windows on Windows.");
  const installer = join(outputDir, "windows", "VouySetup.exe");
  if (!(await Bun.file(installer).exists())) throw new Error(`Missing ${installer}. Run build:windows or copy the Windows artifact folder here first.`);
  await run([installer], rootDir);
  console.log(`Started installer: ${installer}`);
}

async function installMac() {
  if (platform() !== "darwin") throw new Error("Install the macOS app on macOS.");
  const bundle = join(outputDir, "Vouy.app");
  if (!(await Bun.file(join(bundle, "Contents", "Info.plist")).exists())) throw new Error(`Missing ${bundle}. Run bun run build:mac first.`);
  await run(["ditto", bundle, "/Applications/Vouy.app"]);
  console.log("Installed: /Applications/Vouy.app");
}

const command = Bun.argv[2];
try {
  if (command === "linux") await buildLinux();
  else if (command === "windows") await dispatchWindowsBuild();
  else if (command === "mac") {
    if (platform() !== "darwin") throw new Error("Run build:mac on macOS.");
    await setup();
    await run(["bash", join(appDir, "bundle.sh")], appDir);
    console.log(`macOS bundle: ${join(outputDir, "Vouy.app")}`);
  } else if (command === "install-linux") await installLinux();
  else if (command === "install-windows") await installWindows();
  else if (command === "install-mac") await installMac();
  else throw new Error("Usage: bun run build:linux | build:windows | build:mac | install:linux | install:windows | install:mac");
} catch (error) {
  console.error(`\nBuild stopped: ${error instanceof Error ? error.message : error}`);
  process.exit(1);
}
