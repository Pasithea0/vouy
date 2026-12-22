// The product description, contact details and owner, kept the same on every page.
export const about = "Vouy is an AI desktop agent for building apps, launching sites and getting everyday work done. It runs on macOS, Windows and Linux.";
export const contact = "contact@vo.uy";

const former = "Build apps, launch sites and organize everyday work with Vouy, a native AI agent for macOS, Windows and Linux. Search your project, edit code, run tests and review changes with local or hosted models.";
const formTitle = "Sponsor form";
const formText = "When you send the form on the sponsors page, we store your name, email, company or website and message in a private Cloudflare database so we can reply. Email us to have it deleted.";
const legal: Record<string, string> = {
  privacy: "How Vouy handles your data, on your computer and on vo.uy.",
  terms: "The terms for using the Vouy website, documentation and downloads.",
  licenses: "Licenses for Vouy and the third-party software, fonts and artwork it includes.",
};

export function patchCompany(name: string, text: string): string {
  text = text.replaceAll(former, about);
  const html = name.endsWith(".html");
  const q = html ? '\\"' : '"';
  const s = (value: string) => value.replaceAll('"', q);
  if (html && !text.includes('href="/about"')) {
    text = text.replaceAll('<a href="/sponsors">Sponsors</a></div>', `<a href="/about">About</a><a href="/sponsors">Sponsors</a><a href="mailto:${contact}">${contact}</a></div>`);
  }
  const sponsors = s('["$","a","Sponsors",{"href":"/sponsors","children":"Sponsors"}]');
  const aboutLink = s('["$","a","About",{"href":"/about","children":"About"}],');
  if (!text.includes(aboutLink)) {
    text = text.replaceAll(sponsors, aboutLink + sponsors + s(`,["$","a","Email",{"href":"mailto:${contact}","children":"${contact}"}]`));
  }
  if (!text.includes("or use the ")) {
    text = text
      .replaceAll("<p>Contact Woozlit through the <a", `<p>Email Woozlit at <a href="mailto:${contact}">${contact}</a> or use the <a`)
      .replaceAll(s('"Contact Woozlit through the ",'), s(`"Email Woozlit at ",["$","a","mail",{"href":"mailto:${contact}","children":"${contact}"}]," or use the ",`));
  }
  if (!text.includes(formText)) {
    text = text
      .replaceAll("<h2>Privacy requests</h2>", `<h2>${formTitle}</h2><p>${formText}</p><h2>Privacy requests</h2>`)
      .replaceAll(s('["$","h2",null,{"children":"Privacy requests"}]'), s(`["$","h2","form",{"children":"${formTitle}"}],["$","p","form-text",{"children":"${formText}"}],["$","h2",null,{"children":"Privacy requests"}]`));
  }
  const line = legal[name.replace(".html", "")];
  if (html && line && !text.includes('name="description"')) text = text.replace("</title>", `</title><meta name="description" content="${line}"/>`);
  return text;
}
