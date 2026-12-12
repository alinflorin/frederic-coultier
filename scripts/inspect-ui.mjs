// Drives the real Tauri webview through tauri-driver (pnpm driver:install, pnpm driver) and reports layout problems.
// Usage: node scripts/inspect-ui.mjs [outDir]   (tauri dev may keep running; the debug binary must exist)
import { spawn } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const out = resolve(process.argv[2] ?? "/tmp/fc-inspect");
mkdirSync(out, { recursive: true });
const base = "http://127.0.0.1:4444";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function wd(method, path, body) {
  const r = await fetch(base + path, { method, headers: { "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });
  const j = await r.json();
  if (j.value?.error) throw new Error(j.value.error + ": " + j.value.message);
  return j.value;
}

const driver = spawn(resolve(root, ".tools/bin/tauri-driver"), ["--port", "4444"], { stdio: "inherit" });
let sid;
const cleanup = async () => {
  try { if (sid) await wd("DELETE", "/session/" + sid); } catch {}
  driver.kill();
};
process.on("SIGINT", async () => { await cleanup(); process.exit(1); });
await sleep(1500);

sid = (await wd("POST", "/session", {
  capabilities: { alwaysMatch: { "tauri:options": { application: resolve(root, "src-tauri/target/debug/frederic-coultier") } } },
})).sessionId;
const S = "/session/" + sid;
const exec = (script, ...args) => wd("POST", S + "/execute/sync", { script, args });
const shot = async (name) => {
  const b64 = await wd("GET", S + "/screenshot");
  writeFileSync(resolve(out, name + ".png"), Buffer.from(b64, "base64"));
};
const resize = (width, height) => wd("POST", S + "/window/rect", { x: 0, y: 0, width, height });

/** Runs in the page: elements that scroll sideways, stick out of their dialog or of the window. */
const AUDIT = `
const out = [];
const vw = document.documentElement.clientWidth, vh = document.documentElement.clientHeight;
const desc = (e) => e.tagName.toLowerCase() + (e.id ? "#" + e.id : "") + (typeof e.className === "string" && e.className ? "." + e.className.split(" ").filter(Boolean).slice(0, 3).join(".") : "") + " [" + (e.textContent || "").trim().slice(0, 30).replace(/\\s+/g, " ") + "]";
const scope = document.querySelector('[role="dialog"]') || document.body;
if (document.documentElement.scrollWidth > vw) out.push("page scrolls sideways " + document.documentElement.scrollWidth + ">" + vw);
const dlgOpen = document.querySelector('[role="dialog"]');
for (const e of (dlgOpen ? dlgOpen.querySelectorAll("*") : document.querySelectorAll("*"))) {
  const cs = getComputedStyle(e);
  if (cs.display === "none" || cs.visibility === "hidden") continue;
  const r = e.getBoundingClientRect();
  if (!r.width || !r.height) continue;
  if (e.scrollWidth > e.clientWidth + 1 && e.clientWidth > 0 && cs.overflowX !== "visible" && e.tagName !== "HTML" && e.tagName !== "BODY" && e.tagName !== "CANVAS" && cs.textOverflow !== "ellipsis")
    {
      const er = e.getBoundingClientRect();
      const wide = [...e.querySelectorAll("*")].filter((c) => c.getBoundingClientRect().right > er.left + e.clientWidth + 1 && c.getBoundingClientRect().width > 0).slice(0, 3).map(desc);
      out.push("h-scroll(" + cs.overflowX + ") " + desc(e) + " " + e.scrollWidth + ">" + e.clientWidth + " culprits: " + wide.join(" | "));
    }
  if (e.scrollWidth > e.clientWidth + 1 && cs.overflowX === "visible" && e.clientWidth > 0 && ["DIV","SPAN","LABEL","BUTTON","P"].includes(e.tagName) && e.children.length === 0 && cs.textOverflow !== "ellipsis")
    out.push("text overflows " + desc(e) + " " + e.scrollWidth + ">" + e.clientWidth);
  if (r.right > vw + 1 || r.left < -1) out.push("outside window " + desc(e) + " l=" + Math.round(r.left) + " r=" + Math.round(r.right));
  const dlg = e.closest('[role="dialog"]');
  if (dlg && dlg !== e) {
    const d = dlg.getBoundingClientRect();
    if (r.right > d.right + 1 || r.left < d.left - 1) out.push("sticks out of dialog " + desc(e) + " l=" + Math.round(r.left) + " r=" + Math.round(r.right) + " dialog " + Math.round(d.left) + ".." + Math.round(d.right));
  }
}
return [...new Set(out)].slice(0, 40);
`;

const audit = (label) => exec(AUDIT).then((l) => { if (l.length) report.push({ label, problems: l }); return l; });
const report = [];
const click = (re) => exec(`
  const re = new RegExp(arguments[0], "i");
  const els = [...document.querySelectorAll('button,[role="tab"],[role="menuitem"],a,[role="button"],label,[role=option]')].filter((e) => e.offsetParent !== null && [(e.textContent || "").trim(), e.getAttribute("aria-label") || "", e.title || ""].some((s) => re.test(s)));
  if (!els.length) return false;
  els.sort((a, b) => (a.textContent || "").length - (b.textContent || "").length);
  els[0].click(); return (els[0].textContent || "").trim().slice(0, 40);`, re.source ?? re);
const esc = () => exec("document.dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true})); document.querySelector('[role=dialog] button.mantine-Modal-close')?.click();");
const text = () => exec("return document.body.innerText.slice(0, 1500)");

export { wd, exec, shot, resize, audit, report, click, esc, text, sleep, out, cleanup, S };

if (!process.argv.includes("--lib")) {
  await sleep(3000);
  const SIZES = [[1280, 800], [1000, 700], [800, 600]];
  const run = (await import(resolve(root, "scripts/inspect-steps.mjs"))).default;
  try {
    await run({ wd, exec, shot, resize, audit, report, click, esc, text, sleep, SIZES });
  } finally {
    writeFileSync(resolve(out, "report.json"), JSON.stringify(report, null, 1));
    console.log(JSON.stringify(report, null, 1));
    await cleanup();
    process.exit(0);
  }
}
