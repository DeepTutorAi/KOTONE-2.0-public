// Serves the app's src/ folder read-only, with a stubbed Tauri bridge, so the Control Center and the
// Local AI Setup window can be opened in a browser without the app. Nothing is downloaded and no
// game folder is touched. The pages get the app's own Content-Security-Policy.
// Usage: node tests/ui-harness/browser/server.mjs [port]
//   http://127.0.0.1:<port>/            Control Center (stub.js; query flags are listed there)
//   http://127.0.0.1:<port>/setup.html  Local AI Setup window (setup-stub.js)
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..", "..", "..");
const srcDir = path.join(root, "src");
const port = Number(process.argv[2] || 5190);
const csp = JSON.parse(fs.readFileSync(path.join(root, "src-tauri", "tauri.conf.json"), "utf8")).app.security.csp;
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".png": "image/png", ".webp": "image/webp", ".ttf": "font/ttf" };
// Each page gets its stub as the first script, before the page's own modules read window.__TAURI__.
const PAGES = {
  "/": { file: "control-center.html", stub: "stub.js" },
  "/control-center.html": { file: "control-center.html", stub: "stub.js" },
  "/setup.html": { file: "setup.html", stub: "setup-stub.js" },
};
const STUBS = new Set(["/stub.js", "/setup-stub.js"]);

http.createServer((req, res) => {
  const { pathname } = new URL(req.url, "http://localhost");
  const page = PAGES[pathname];
  if (page) {
    const html = fs.readFileSync(path.join(srcDir, page.file), "utf8")
      .replace("<head>", `<head>\n    <script src="/${page.stub}"></script>`);
    res.writeHead(200, { "content-type": "text/html", "content-security-policy": csp, "cache-control": "no-store" });
    res.end(html);
    return;
  }
  const file = STUBS.has(pathname) ? path.join(here, pathname.slice(1)) : path.join(srcDir, path.normalize(pathname));
  if (!STUBS.has(pathname) && !file.startsWith(srcDir + path.sep)) {
    res.writeHead(403);
    res.end();
    return;
  }
  fs.readFile(file, (err, data) => {
    if (err) {
      res.writeHead(404);
      res.end();
      return;
    }
    res.writeHead(200, { "content-type": TYPES[path.extname(file)] || "application/octet-stream", "cache-control": "no-store" });
    res.end(data);
  });
}).listen(port, "127.0.0.1", () => console.log(`UI harness on http://127.0.0.1:${port}/ and http://127.0.0.1:${port}/setup.html`));
