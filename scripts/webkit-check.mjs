#!/usr/bin/env node
// WebKit checks of the packaged GitLab page, set up the way OpenIDEA's desktop app shows it: the page in an
// <iframe sandbox="allow-scripts"> (an opaque origin) from another origin, served with
// `Access-Control-Allow-Origin: *` and a sandboxing CSP, a `window.openidea` bridge injected first, and the
// IDE theme posted only after the frame has loaded. The host side answers like the plugin does.
//
//   PLAYWRIGHT=/path/to/node_modules/playwright node scripts/webkit-check.mjs
//
// Needs Playwright's WebKit (`npx playwright install webkit`).
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { extname, join, normalize } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = fileURLToPath(new URL("../plugins/better-gitlab/web/resources/", import.meta.url));
const playwright = await import(pathToFileURL(join(process.env.PLAYWRIGHT || "playwright", "index.mjs")).href)
  .catch(() => import("playwright"));
const { webkit } = playwright.default || playwright;

// The part of OpenIDEA's frame bridge the page uses: messages both ways and the theme.
const BRIDGE = `<script>(() => {
  const listeners = [], root = document.documentElement;
  addEventListener("message", e => {
    const m = e.data;
    if (e.source !== parent || !m || m.tag !== "openidea-view") return;
    if (m.theme) {
      for (const [k, v] of Object.entries(m.theme.vars)) root.style.setProperty(k, v);
      root.dataset.theme = m.theme.dark ? "dark" : "light";
      root.style.colorScheme = m.theme.dark ? "dark" : "light";
    } else if (typeof m.text === "string") for (const l of listeners) { try { l(m.text); } catch (err) { console.error(err); } }
  });
  window.openidea = Object.freeze({
    postMessage: text => parent.postMessage({ tag: "openidea-view", text: String(text) }, "*"),
    onMessage: fn => { if (typeof fn === "function") listeners.push(fn); },
  });
})();</script>`;
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".woff2": "font/woff2" };

function serve(port, handler) {
  return new Promise(resolve => { const server = createServer(handler); server.listen(port, "127.0.0.1", () => resolve(server)); });
}
const page = await serve(0, async (req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, "http://x").pathname)).replace(/^\/+/, "");
  if (path.startsWith("..")) { res.writeHead(404).end(); return; }
  try {
    let body = await readFile(join(ROOT, path));
    const headers = { "Content-Type": TYPES[extname(path)] || "application/octet-stream", "Access-Control-Allow-Origin": "*" };
    if (path.endsWith(".html")) {
      const origin = `http://127.0.0.1:${page.address().port}`;
      headers["Content-Security-Policy"] = `sandbox allow-scripts; default-src 'none'; script-src ${origin} 'unsafe-inline'; style-src ${origin} 'unsafe-inline'; img-src ${origin} data:; font-src ${origin} data:`;
      body = String(body).replace(/<head>/i, `<head>${BRIDGE}`);
    }
    res.writeHead(200, headers).end(body);
  } catch { res.writeHead(404).end(); }
});
const HOST = `<!doctype html><html><body style="margin:0;background:rgb(1, 2, 3)">
<iframe id="f" sandbox="allow-scripts" style="border:0;width:100vw;height:100vh;display:block;background:transparent"></iframe>
<script>
window.sent = [];
let model = null, themed = true;
const f = document.getElementById("f");
window.post = obj => f.contentWindow.postMessage({ tag: "openidea-view", text: JSON.stringify(obj) }, "*");
window.reply = (r, m) => post({ channel: "ui-kit", frameId: r.frameId, sequence: r.sequence, project: "/project", model: m, error: null });
addEventListener("message", e => {
  const d = e.data; if (!d || d.tag !== "openidea-view" || typeof d.text !== "string") return;
  const r = JSON.parse(d.text); sent.push(r);
  if (r.op === "notify" || r.op === "client-error") post({ channel: "ui-kit", frameId: r.frameId, sequence: r.sequence, notified: true });
  else if (r.op === "opaque-message" && JSON.parse(r.message).gl === "refresh-list") setTimeout(() => post({ channel: "ui-kit-refresh", targetView: "merge-requests" }), 50);
  else if (r.op === "render" || r.op === "event" || r.op === "command") {
    const next = (window.nextModel && window.nextModel(r)) || model;
    if (next !== "drop") setTimeout(() => reply(r, next), 20);
  }
});
window.theme = { dark: true, vars: {} };
f.addEventListener("load", () => { if (themed) f.contentWindow.postMessage({ tag: "openidea-view", theme: window.theme }, "*"); });
window.start = (src, m, withTheme = true) => { model = m; themed = withTheme; f.src = src; };
</script></body></html>`;
const host = await serve(0, (req, res) => res.writeHead(200, { "Content-Type": "text/html" }).end(HOST));

// The list as the plugin sends it: a checked-out merge request, an inline Check Out action and the
// background poll of a list shown from the cache.
const listModel = () => ({
  title: "Merge Requests", activeView: "merge-requests", plugin: "Better GitLab", uiLanguage: "", status: "g/p · Assigned to me",
  countLabel: "merge requests", activateExpandable: true, contextButtons: [], fieldActions: {}, iconButtons: null, toolbarGroups: null,
  actions: [{ id: "checkout-merge-request", label: "Check Out Branch", kind: "mr", icon: "branch", inline: true }],
  toolbar: [{ enabled: true, icon: "refresh", key: "refresh", label: "Refresh" }, { enabled: true, icon: "filter", key: "filter", label: "Assigned to me" }],
  viewTabs: [{ id: "merge-requests", label: "Merge Requests" }, { id: "merge-request", label: "Details" }, { id: "gitlab-projects", label: "Projects" }],
  body: {
    kind: "tree",
    backgroundPoll: { intervalMs: 150, message: { gl: "refresh-list" } },
    items: [
      { key: "mr:7", label: "!7 Zoom into the parser", detail: "Checked out · ann · feature/zoom → main", icon: "github-pr-open", expandable: true, expanded: false, parent: null },
      ...Array.from({ length: 30 }, (_, n) => ({ key: `mr:${n + 10}`, label: `!${n + 10} Change ${n}`, detail: "bob · feat/x → main", icon: "github-pr-open", expandable: true, expanded: false, parent: null })),
    ],
  },
});
const THEMES = {
  dark: { dark: true, vars: { "--openidea-bg": "rgb(43, 45, 48)", "--openidea-fg": "rgb(223, 225, 229)", "--openidea-border": "rgb(30, 31, 34)", "--openidea-accent": "rgb(53, 116, 240)" } },
  light: { dark: false, vars: { "--openidea-bg": "rgb(247, 248, 250)", "--openidea-fg": "rgb(0, 0, 0)", "--openidea-border": "rgb(235, 236, 240)", "--openidea-accent": "rgb(53, 116, 240)" } },
};

const failures = [];
const check = (ok, what) => { console.log(`${ok ? "ok  " : "FAIL"} ${what}`); if (!ok) failures.push(what); };
const browser = await webkit.launch();
const hostUrl = `http://localhost:${host.address().port}/`, pageUrl = `http://127.0.0.1:${page.address().port}/hub.html`;
async function open(themeName, options = {}) {
  const tab = await browser.newPage({ viewport: { width: 420, height: 600 }, colorScheme: themeName === "dark" ? "light" : "dark" });
  await tab.goto(hostUrl);
  await tab.evaluate(([t]) => { window.theme = t; }, [THEMES[themeName]]);
  await tab.evaluate(([src, m, withTheme]) => window.start(src, m, withTheme), [pageUrl, listModel(), options.theme !== false]);
  await tab.waitForFunction(() => window.sent.some(r => r.op === "render"));
  const frame = tab.frames().find(f => f.url().startsWith(pageUrl));
  return { tab, frame, sent: () => tab.evaluate(() => window.sent) };
}

for (const themeName of ["dark", "light"]) {
  // 1. First paint: until the IDE theme arrives the page is transparent (the IDE panel shows through).
  {
    const { tab, frame } = await open(themeName, { theme: false });
    await tab.waitForTimeout(300);
    const before = await frame.evaluate(() => ({ visibility: getComputedStyle(document.body).visibility, background: getComputedStyle(document.body).backgroundColor }));
    check(before.visibility === "hidden" && /rgba\(0, 0, 0, 0\)|transparent/.test(before.background), `${themeName}: first frame without the theme is transparent (${JSON.stringify(before)})`);
    await tab.evaluate(t => document.getElementById("f").contentWindow.postMessage({ tag: "openidea-view", theme: t }, "*"), THEMES[themeName]);
    await frame.waitForSelector("tbody tr");
    const after = await frame.evaluate(() => ({ visibility: getComputedStyle(document.body).visibility, body: getComputedStyle(document.body).backgroundColor, tabs: getComputedStyle(document.getElementById("view-tabs")).backgroundColor }));
    const ide = THEMES[themeName].vars["--openidea-bg"];
    check(after.visibility === "visible" && after.body === ide && after.tabs === ide, `${themeName}: with the theme, page and tab strip use the IDE colour (${JSON.stringify(after)})`);
    await tab.close();
  }
  // 2. The reported state: a checked-out merge request, search "Zo", hovering its Check Out button.
  {
    const { tab, frame, sent } = await open(themeName);
    await frame.waitForSelector("tbody tr");
    await frame.locator("#search").click();
    await frame.locator("#search").pressSequentially("Zo", { delay: 50 });
    const row = frame.locator("tbody tr").first();
    for (let i = 0; i < 10; i++) { await row.hover(); await tab.waitForTimeout(40); await tab.mouse.move(5, 560); await tab.waitForTimeout(40); }
    await row.locator(".row-inline-actions button").hover();
    await tab.waitForTimeout(1500);
    const rows = await frame.locator("tbody tr").count();
    const ops = await sent();
    check(rows === 1, `${themeName}: the search keeps the one matching row (${rows})`);
    check(!ops.some(r => r.op === "notify" || r.op === "client-error"), `${themeName}: no errors or notifications (${JSON.stringify(ops.filter(r => r.op === "notify" || r.op === "client-error"))})`);
    check(ops.filter(r => r.op === "opaque-message").length <= 2, `${themeName}: the background poll does not loop (${ops.filter(r => r.op === "opaque-message").length} polls)`);
    await row.locator(".row-inline-actions button").click();
    await tab.waitForFunction(() => window.sent.some(r => r.op === "command" && r.id === "checkout-merge-request" && r.key === "mr:7"));
    await tab.waitForTimeout(200);
    check(await frame.evaluate(() => [...document.querySelectorAll("#toolbar button")].every(b => !b.disabled)), `${themeName}: toolbar usable after Check Out`);
    await tab.close();
  }
}

// 3. A failing update leaves the controls usable and reports the real error once, with its location.
{
  const { tab, frame, sent } = await open("dark");
  await frame.waitForSelector("tbody tr");
  await tab.evaluate(() => { window.nextModel = () => ({ title: "Merge Requests", activeView: "merge-requests", toolbar: [], body: null }); });
  await frame.locator("#toolbar button").first().click();
  await tab.waitForFunction(() => window.sent.some(r => r.op === "client-error"), null, { timeout: 5000 }).catch(() => {});
  await tab.evaluate(() => { window.nextModel = null; });
  const errors = (await sent()).filter(r => r.op === "client-error");
  check(errors.length === 1 && errors[0].notify && !/Script error/.test(errors[0].message) && errors[0].stack && errors[0].source.endsWith(".js") && errors[0].line > 0,
    `a broken update is reported with its message and location (${JSON.stringify(errors.map(e => [e.message, e.source, e.line, e.where]))})`);
  check(await frame.evaluate(() => [...document.querySelectorAll("#toolbar button")].every(b => !b.disabled) && document.getElementById("content").getAttribute("aria-busy") === "false"),
    "the controls stay usable after it");
  // 4. An error that repeats (a listener failing on every click) is one report, never a flood.
  await frame.evaluate(() => document.getElementById("status").addEventListener("click", () => { null.boom; }));
  for (let i = 0; i < 15; i++) await frame.locator("#status").click({ force: true });
  await frame.evaluate(() => { for (let i = 0; i < 15; i++) setTimeout(() => { undefined.tick; }, i); });
  await tab.waitForTimeout(300);
  const all = (await sent()).filter(r => r.op === "client-error" || r.op === "notify");
  check(all.length === 3 && all.every(r => r.op === "client-error"), `repeated errors are reported once each (${JSON.stringify(all.map(r => [r.op, r.message, r.where]))})`);
  await tab.close();
}

// 5. A request the host never answers (the plugin call failed) does not leave the controls disabled.
{
  const { tab, frame, sent } = await open("dark");
  await frame.waitForSelector("tbody tr");
  await tab.evaluate(() => { window.nextModel = r => r.op === "event" ? "drop" : undefined; });
  await frame.locator("#toolbar button").first().click();
  const disabled = () => frame.evaluate(() => [...document.querySelectorAll("#toolbar button, #view-tabs button")].some(b => b.disabled));
  check(await disabled(), "while a request is out, toolbar and tabs are disabled");
  await tab.waitForTimeout(10500);
  check(!(await disabled()), `without an answer they work again after 10 s (${await frame.evaluate(() => [...document.querySelectorAll("#toolbar button, #view-tabs button")].filter(b => b.disabled).map(b => b.parentElement.id + ":" + (b.title || b.textContent)).join(","))})`);
  const quiet = (await sent()).filter(r => r.op === "client-error" || r.op === "notify");
  check(quiet.length === 1 && quiet[0].notify === false, `that goes to the IDE log, not a notification (${JSON.stringify(quiet.map(r => [r.message, r.notify]))})`);
  await tab.close();
}

await browser.close();
page.close(); host.close();
if (failures.length) { console.error(`${failures.length} WebKit check(s) failed`); process.exit(1); }
console.log("WebKit checks passed");
