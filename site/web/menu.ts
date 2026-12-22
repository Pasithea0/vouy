// Adds About and Sponsors to the main menu. The script gets a new name so browsers don't keep an old copy.
import { join } from "node:path";
import { Glob } from "bun";

export async function addPagesToMenu(out: string): Promise<number> {
  const app = join(out, "_next/static/chunks/app");
  const from = '(0,r.jsx)("a",{href:"https://github.com/mohameodo/vouy",target:"_blank"';
  const links = '(0,r.jsx)("a",{href:"/about",children:"About"}),(0,r.jsx)("a",{href:"/sponsors",children:"Sponsors"}),';
  for await (const name of new Glob("layout-*.js").scan(app)) {
    if (/-[a-z]\.js$/.test(name)) continue;
    const code = await Bun.file(join(app, name)).text();
    if (!code.includes(from)) continue;
    const next = name.replace(".js", "-m.js");
    await Bun.write(join(app, next), code.replace(from, links + from));
    let pages = 0;
    for await (const page of new Glob("**/*.{html,txt}").scan(out)) {
      const file = Bun.file(join(out, page));
      const text = await file.text();
      const fresh = text.replaceAll(name, next).replaceAll(name.replace(".js", "-s.js"), next);
      if (fresh === text) continue;
      await Bun.write(file, fresh);
      pages++;
    }
    return pages;
  }
  return 0;
}
