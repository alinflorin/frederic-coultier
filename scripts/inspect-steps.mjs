// Scenario for inspect-ui.mjs: opens every dialog and pane at several window sizes (UI language: Romanian).
export default async function run(h) {
  const { exec, shot, resize, audit, click, esc, sleep, SIZES } = h;
  const menu = async (m, item) => { const a = await click("^" + m + "$"); await sleep(400); const r = await click(item); await sleep(800); if (!a || !r) console.log("  MENU FAILED", m, item, a, r); return r; };
  const step = async (name, size, fn) => {
    const [w, hh] = size;
    await fn?.();
    await sleep(500);
    const inner = await exec("return innerWidth + 'x' + innerHeight");
    const p = await audit(name + " @" + w + "x" + hh + " (inner " + inner + ")");
    await shot((name + "-" + w).replace(/[^a-z0-9-]/gi, "_"));
    console.log(name, w, inner, p.length ? p : "ok");
  };
  for (const size of SIZES) { await resize(...size); await sleep(700); await step("welcome", size); }
  await resize(1280, 800); await sleep(800);
  for (let i = 0; i < 10; i++) {
    const c = await click("Deschide exemplul");
    await sleep(2500);
    if (await exec("return /model\\.scad/.test(document.body.innerText)")) break;
    console.log("sample not open yet", c, i);
  }
  for (const size of SIZES) {
    await resize(...size); await sleep(900);
    await step("main", size);
    if (size[0] >= 1000) {
      console.log("toolbar:", JSON.stringify(await exec("return [...document.querySelectorAll('[aria-label=\"Previzualizare\"] button')].map(b=>b.getAttribute('aria-label')||b.title)")));
      await click("Atașează fișiere|Desenează"); await sleep(500); await step("chat-attach-menu", size);
      await click("Desenează o schiță"); await sleep(1000); await step("sketch", size); await esc(); await sleep(500);
    } else {
      for (const tab of ["^Chat$", "^Previzualizare$", "^Sursă$"]) { await click(tab); await sleep(600); await step("tab-" + tab.replace(/\W/g, ""), size); }
    }
    for (const tab of ["General", "Material", "Imprimare", "Optimizare", "Verific"]) {
      await menu("Setări", "Setări proiect"); await sleep(400);
      await click("^" + tab); await sleep(500);
      await step("settings-" + tab, size);
      await esc(); await sleep(500);
    }
    await menu("Setări", "Setări aplicație"); await step("prefs", size); await esc(); await sleep(500);
    await menu("Fișier", "Exportă"); await step("export", size); await esc(); await sleep(500);
    await menu("Fișier", "Istoric versiuni"); await step("history", size); await esc(); await sleep(500);
    await menu("Ajutor", "Bază de cunoștințe"); await step("kb", size); await esc(); await sleep(500);
    await menu("Ajutor", "Despre"); await step("about", size); await esc(); await sleep(500);
  }
}
