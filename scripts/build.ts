const [target = "", ...rest] = process.argv.slice(2);
const install = rest.includes("--install");
const onWindows = process.platform === "win32";
const root = new URL("..", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1");

let cmd: string[];
if (target === "windows" && onWindows) {
  cmd = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", `${root}scripts/build-windows.ps1`, ...(install ? ["-Install"] : [])];
} else if (onWindows) {
  console.error("On Windows, build the Windows version: bun run build:windows");
  process.exit(1);
} else {
  cmd = ["bash", `${root}scripts/build-app.sh`, target, ...(install ? ["--install"] : [])];
}

const proc = Bun.spawn(cmd, { stdio: ["inherit", "inherit", "inherit"] });
process.exit(await proc.exited);
