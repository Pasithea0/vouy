import { execFileSync } from "node:child_process";
import { readdirSync, lstatSync } from "node:fs";
import { join } from "node:path";

const paths = [];
function walk(dir, prefix = "") {
  for (const name of readdirSync(dir)) {
    const file = join(dir, name);
    const path = prefix + name;
    const stat = lstatSync(file);
    if (stat.isDirectory()) walk(file, path + "/");
    else paths.push(path);
  }
}
const target = process.argv[2];
if (target) walk(target);
else paths.push(...execFileSync("git", ["diff", "--cached", "--name-only", "--diff-filter=ACMR", "-z"], {encoding:"utf8"}).split("\0").filter(Boolean));
const local = /(^|\/)(\.local-tests|testing|\.env(?:\..*)?|\.google-oauth-client-secret|keys\.json|auth\.json|xcuserdata|node_modules|\.zig-cache|\.DS_Store)(\/|$)|\.(?:pem|key|p8|p12|xcuserstate|log)$/i;
const tests = /(^|\/)(?:tests?|__tests__|test-results|playwright-report)(\/|$)|\.(test|spec)\.|(^|\/)test[-_]|browser-test-terminal/i;
const blocked = paths.filter(path => local.test(path) || (target && tests.test(path)));
if (blocked.length) {
  console.error("Review these paths before shipping\n" + blocked.join("\n"));
  process.exitCode = 1;
} else console.log("Checked " + paths.length + (target ? " package paths" : " staged paths"));
