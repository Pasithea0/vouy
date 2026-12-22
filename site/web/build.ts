import { cp } from "node:fs/promises";
import { join } from "node:path";
import { Glob } from "bun";
import { patchCompany } from "./company";
import { addPagesToMenu } from "./menu";

const here = import.meta.dir;
const out = join(here, "../../wiki/out");
const start = "/*site/web*/";

function patchMarkup(text: string): string {
  if (!text.includes('href="/sponsors"')) {
    text = text.replace('<a href="/docs">Wiki</a></div><div><h3>', '<a href="/docs">Wiki</a><a href="/sponsors">Sponsors</a></div><div><h3>');
  }
  return text
    .replace(/<link rel="preload" href="\/demo\/[a-z]+\.webp" as="image"\/>/g, "")
    .replace(/<img (class="(?:selected)?" src="\/demo\/)/g, '<img loading="lazy" $1')
    .replace(/(<\/a>)<a href="\/download">Download Vouy<svg/g, '$1<a tabindex="-1" aria-hidden="true" href="/download">Download Vouy<svg');
}

function patchFlight(text: string, q: string): string {
  const s = (value: string) => value.replaceAll('"', q);
  const wiki = s('["$","$L6","Wiki",{"href":"/docs","children":"Wiki"}]');
  const plain = wiki.replace("$L6", "$L");
  const link = s(',["$","a","Sponsors",{"href":"/sponsors","children":"Sponsors"}]');
  if (!text.includes(link)) {
    const pattern = new RegExp(plain.replace(/[\\^$.*+?()[\]{}|]/g, "\\$&").replace("\\$L", "\\$L[0-9a-f]+"), "g");
    text = text.replace(pattern, (match) => match + link);
  }
  const lineEnd = q === '"' ? "\n" : "\\n";
  for (const name of ["workspace", "review", "crew"]) {
    text = text.replaceAll(s(`:HL["/demo/${name}.webp","image"]`) + lineEnd, "");
    for (const cls of ["selected", ""]) {
      text = text.replaceAll(s(`{"className":"${cls}","src":"/demo/${name}.webp"`), s(`{"loading":"lazy","className":"${cls}","src":"/demo/${name}.webp"`));
    }
  }
  for (let i = 1; i < 12; i++) {
    text = text.replaceAll(s(`"Download Vouy-${i}",{"href"`), s(`"Download Vouy-${i}",{"tabIndex":-1,"aria-hidden":true,"href"`));
  }
  return text;
}

let changed = 0;
let linked = 0;
for await (const name of new Glob("**/*.{html,txt}").scan(out)) {
  if (name === "sponsors.html" || name === "about.html") continue;
  const file = Bun.file(join(out, name));
  const before = await file.text();
  const linkedPage = name.endsWith(".html") ? patchFlight(patchMarkup(before), '\\"') : patchFlight(before, '"');
  const after = patchCompany(name, linkedPage);
  if (after.includes("foot-grid")) {
    if (!after.includes("/sponsors") || !after.includes("/about")) throw new Error(`No footer link added to ${name}`);
    linked++;
  }
  if (after === before) continue;
  await Bun.write(file, after);
  changed++;
}

for await (const name of new Glob("_next/static/css/*.css").scan(out)) {
  const file = Bun.file(join(out, name));
  const base = (await file.text()).split(start)[0];
  const extra = (await Bun.file(join(here, "site.css")).text()).replaceAll("\n", "");
  await Bun.write(file, base + start + extra);
}

const sitemap = Bun.file(join(out, "sitemap.xml"));
const map = await sitemap.text();
const missing = ["about", "sponsors"].filter((page) => !map.includes(`https://vo.uy/${page}<`));
if (missing.length) {
  await Bun.write(sitemap, map.replace("</urlset>", missing.map((page) => `<url>\n<loc>https://vo.uy/${page}</loc>\n</url>\n`).join("") + "</urlset>"));
}

await addPagesToMenu(out);
await cp(join(here, "sponsors.html"), join(out, "sponsors.html"));
await cp(join(here, "about.html"), join(out, "about.html"));
await cp(join(here, "about"), join(out, "about"), { recursive: true });
await cp(join(here, "sponsors"), join(out, "sponsors"), { recursive: true });
await cp(join(here, "landing"), join(out, "landing"), { recursive: true });
console.log(`${linked} files carry the footer link, ${changed} changed`);
