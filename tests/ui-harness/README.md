# UI harness

Checks the frontend in `src/` without starting the app. Requires Node.js only; nothing is downloaded and no game folder is touched.

## Run every check

```sh
npm run test:ui
```

This runs `tests/ui-harness/run-all.mjs`: the node unit tests (`src/*.test.mjs`), `node --check` on every `src/**/*.js` file and every scenario in this folder. It prints one PASS or FAIL line per check and exits with 1 when any check fails.

## Run one scenario

```sh
node tests/ui-harness/d5-pages-scenarios.mjs
```

Each scenario loads the real Control Center or setup window modules with a small stand-in DOM and a stubbed Tauri bridge, and prints its checks with a `passed` count. `check-ids.mjs` reports element ids that scripts look up but no page defines, and `hotfix-frontend-asserts.mjs` evaluates the frontend text pins in `src-tauri/src/tests/hotfix_tests.rs`. A repository path can be passed as the first argument; the default is this repository.

## Open the pages in a browser

```sh
node tests/ui-harness/browser/server.mjs 5190
```

- `http://127.0.0.1:5190/` opens the Control Center with `browser/stub.js` (flags such as `?en&light&dev&noai` are listed at the top of that file).
- `http://127.0.0.1:5190/setup.html` opens the Local AI Setup window with `browser/setup-stub.js` (`?lang=en&theme=light&dev=1`).

The server serves `src/` read-only with the app's own Content-Security-Policy from `src-tauri/tauri.conf.json`.
