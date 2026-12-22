use crate::translator::runtime::{
    get_installed_model_path_for_id, get_model_path, get_model_path_for_id,
};
use std::fs;
use std::path::{Path, PathBuf};

const SETUP_WINDOW_SCRIPT: &str = "../src/setup.js";

/// Every frontend script: `*.js` under ../src, recursively, sorted by path. Node test
/// files (`*.test.mjs`) are not `.js` files.
fn frontend_js_files() -> Vec<PathBuf> {
    fn collect(folder: &Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(folder).expect("Failed to read a frontend source folder") {
            let path = entry
                .expect("Failed to read a frontend source entry")
                .path();
            if path.is_dir() {
                collect(&path, files);
            } else if path.extension().is_some_and(|extension| extension == "js") {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    collect(Path::new("../src"), &mut files);
    files.sort();
    files
}

/// The Control Center's code wherever it lives: every frontend script except the setup
/// window's, so source pins keep checking the same strings when code moves into a module.
/// The setup window is left out because it legitimately calls setup commands that the
/// Control Center must not call.
fn control_center_js() -> String {
    frontend_js_files()
        .iter()
        .filter(|path| path.as_path() != Path::new(SETUP_WINDOW_SCRIPT))
        .map(|path| fs::read_to_string(path).expect("Failed to read a frontend script"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Collects the text of every string and template literal in a script. Comments and
/// regular expression literals are skipped; the `${...}` parts of a template are scanned
/// as code and appear as `${}` in the template text.
struct JsLiteralScanner {
    chars: Vec<char>,
    pos: usize,
    literals: Vec<String>,
}

impl JsLiteralScanner {
    fn literals(source: &str) -> Vec<String> {
        let mut scanner = Self {
            chars: source.chars().collect(),
            pos: 0,
            literals: Vec::new(),
        };
        scanner.scan_code(false);
        scanner.literals
    }

    fn peek(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn is_word_char(c: char) -> bool {
        c.is_alphanumeric() || c == '_' || c == '$'
    }

    /// Scans code to the end, or inside a template to the `}` that closes its `${`.
    fn scan_code(&mut self, inside_template: bool) {
        let mut depth = 0usize;
        let mut regex_allowed = true;
        while let Some(c) = self.peek(0) {
            match c {
                '/' if self.peek(1) == Some('/') => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.pos += 1;
                    }
                }
                '/' if self.peek(1) == Some('*') => {
                    self.pos += 2;
                    while self.peek(0).is_some()
                        && !(self.peek(0) == Some('*') && self.peek(1) == Some('/'))
                    {
                        self.pos += 1;
                    }
                    self.pos += 2;
                }
                '/' if regex_allowed => {
                    self.skip_regex();
                    regex_allowed = false;
                }
                '\'' | '"' => {
                    self.read_quoted(c);
                    regex_allowed = false;
                }
                '`' => {
                    self.read_template();
                    regex_allowed = false;
                }
                '}' if inside_template && depth == 0 => {
                    self.pos += 1;
                    return;
                }
                c if Self::is_word_char(c) => {
                    let start = self.pos;
                    while self.peek(0).is_some_and(Self::is_word_char) {
                        self.pos += 1;
                    }
                    let word: String = self.chars[start..self.pos].iter().collect();
                    regex_allowed = matches!(
                        word.as_str(),
                        "return"
                            | "typeof"
                            | "case"
                            | "do"
                            | "else"
                            | "in"
                            | "of"
                            | "new"
                            | "delete"
                            | "void"
                            | "throw"
                            | "instanceof"
                            | "yield"
                            | "await"
                    );
                }
                c => {
                    match c {
                        '{' => depth += 1,
                        '}' => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    if !c.is_whitespace() {
                        regex_allowed = "(,=:[!&|?{};+-*%<>~^".contains(c);
                    }
                    self.pos += 1;
                }
            }
        }
    }

    fn skip_regex(&mut self) {
        self.pos += 1;
        let mut in_class = false;
        while let Some(c) = self.peek(0) {
            match c {
                '\\' => self.pos += 2,
                '\n' => return,
                '[' => {
                    in_class = true;
                    self.pos += 1;
                }
                ']' => {
                    in_class = false;
                    self.pos += 1;
                }
                '/' if !in_class => {
                    self.pos += 1;
                    while self.peek(0).is_some_and(|c| c.is_ascii_alphabetic()) {
                        self.pos += 1;
                    }
                    return;
                }
                _ => self.pos += 1,
            }
        }
    }

    fn read_quoted(&mut self, quote: char) {
        self.pos += 1;
        let mut literal = String::new();
        while let Some(c) = self.peek(0) {
            if c == quote || c == '\n' {
                self.pos += 1;
                break;
            }
            if c == '\\' {
                literal.extend(self.peek(1));
                self.pos += 2;
                continue;
            }
            literal.push(c);
            self.pos += 1;
        }
        self.literals.push(literal);
    }

    fn read_template(&mut self) {
        self.pos += 1;
        let mut literal = String::new();
        while let Some(c) = self.peek(0) {
            match c {
                '`' => {
                    self.pos += 1;
                    break;
                }
                '\\' => {
                    literal.extend(self.peek(1));
                    self.pos += 2;
                }
                '$' if self.peek(1) == Some('{') => {
                    self.pos += 2;
                    literal.push_str("${}");
                    self.scan_code(true);
                }
                _ => {
                    literal.push(c);
                    self.pos += 1;
                }
            }
        }
        self.literals.push(literal);
    }
}

/// True when markup text sets a `style` attribute, which CSP `style-src 'self'` blocks.
fn has_inline_style_attribute(markup: &str) -> bool {
    let lower = markup.to_ascii_lowercase();
    lower
        .match_indices("style=")
        .any(|(index, _)| index == 0 || lower[..index].ends_with(|c: char| c.is_whitespace()))
}

#[test]
fn test_local_ai_setup_never_click_through() {
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");
    let setup_js = fs::read_to_string("../src/setup.js").expect("Failed to read setup.js");

    assert!(
        !lib_rs.contains("set_overlay_click_through") && !lib_rs.contains("set_click_through"),
        "No backend command may make a Kotone window click-through"
    );
    assert!(
        setup_js.contains("setIgnoreCursorEvents(false)")
            && !setup_js.contains("setIgnoreCursorEvents(true)"),
        "Local AI Setup must only ever turn click-through off"
    );
}

#[test]
fn test_control_center_is_the_only_startup_window() {
    let conf_str = fs::read_to_string("tauri.conf.json").expect("Failed to read tauri.conf.json");
    let conf: serde_json::Value =
        serde_json::from_str(&conf_str).expect("Failed to parse tauri.conf.json");
    let windows = conf["app"]["windows"]
        .as_array()
        .expect("windows config is not an array");

    assert_eq!(
        windows.len(),
        1,
        "Control Center must be the only configured window: no overlay, and runtime-setup stays user-triggered"
    );
    let cc_win = &windows[0];
    assert_eq!(cc_win["label"].as_str(), Some("control-center"));
    assert_eq!(cc_win["visible"].as_bool(), Some(true));
    assert_eq!(cc_win["skipTaskbar"].as_bool(), Some(false));

    let capability_str = fs::read_to_string("capabilities/default.json")
        .expect("Failed to read capabilities/default.json");
    let capability: serde_json::Value =
        serde_json::from_str(&capability_str).expect("Failed to parse capabilities/default.json");
    let capability_windows: Vec<&str> = capability["windows"]
        .as_array()
        .expect("capability windows is not an array")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert_eq!(capability_windows, ["control-center", "runtime-setup"]);
}

/// The methods a script calls on its own window: on `getCurrentWindow()` itself, or on a
/// name bound to it (`const appWindow = getCurrentWindow();`, also when reached through
/// `window.__TAURI__.window.`), with `.` or `?.`.
fn current_window_method_calls(source: &str) -> Vec<String> {
    const CURRENT_WINDOW: &str = "getCurrentWindow()";
    let is_name_char = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut receivers = vec![CURRENT_WINDOW.to_string()];
    for (index, _) in source.match_indices(CURRENT_WINDOW) {
        let before_call =
            source[..index].trim_end_matches(|c| is_name_char(c) || c == '.' || c == '?');
        if let Some(binding) = before_call.trim_end().strip_suffix('=') {
            let binding = binding.trim_end();
            let name_start = binding
                .char_indices()
                .rev()
                .take_while(|&(_, c)| is_name_char(c))
                .last()
                .map(|(start, _)| start);
            if let Some(start) = name_start {
                receivers.push(binding[start..].to_string());
            }
        }
    }
    let mut methods = Vec::new();
    for receiver in &receivers {
        for prefix in [format!("{receiver}."), format!("{receiver}?.")] {
            for (index, _) in source.match_indices(&prefix) {
                let part_of_longer_name = source[..index]
                    .chars()
                    .next_back()
                    .is_some_and(|c| is_name_char(c) || c == '.');
                if receiver != CURRENT_WINDOW && part_of_longer_name {
                    continue;
                }
                let rest = &source[index + prefix.len()..];
                let method: String = rest.chars().take_while(|&c| is_name_char(c)).collect();
                if !method.is_empty() && rest[method.len()..].starts_with('(') {
                    methods.push(method);
                }
            }
        }
    }
    methods
}

/// `setIgnoreCursorEvents` -> `set-ignore-cursor-events` (or `_` for the command name).
fn split_camel_case(name: &str, separator: char) -> String {
    let mut split = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            split.push(separator);
            split.push(c.to_ascii_lowercase());
        } else {
            split.push(c);
        }
    }
    split
}

#[test]
fn test_current_window_scan_finds_bound_and_direct_calls_only() {
    let sample = "const appWindow = getCurrentWindow();\n\
                  await appWindow.hide();\n\
                  getCurrentWindow().setTitle(title);\n\
                  myappWindow.close();\n\
                  this.appWindow.destroy();\n\
                  const label = appWindow.label;\n\
                  if (x == getCurrentWindow()) appWindow.setIgnoreCursorEvents(false);\n\
                  appWindow?.minimize();\n\
                  const setupWindow = window.__TAURI__.window.getCurrentWindow();\n\
                  setupWindow.center();";
    assert_eq!(
        current_window_method_calls(sample),
        [
            "setTitle",
            "hide",
            "setIgnoreCursorEvents",
            "minimize",
            "center"
        ]
    );
    assert_eq!(
        split_camel_case("setIgnoreCursorEvents", '-'),
        "set-ignore-cursor-events"
    );
    assert_eq!(split_camel_case("setFocus", '_'), "set_focus");
}

/// Every window method the frontend calls on its own window must be allowed by the
/// capability both windows share; a missing one fails only at run time, as
/// `appWindow.hide()` did with "window.hide not allowed".
///
/// The mapping relied on:
/// - In the API bundled with tauri 2 (`withGlobalTauri`, scripts/bundle.global.js),
///   `Window.<method>()` invokes `plugin:window|<method in snake_case>`, which the
///   permission `core:window:allow-<method in kebab-case>` allows. The test checks that
///   pairing against the generated ACL manifest.
/// - `core:default` grants `core:window:default`, the read-only getters such as
///   `allow-is-visible`, as listed in the ACL manifest that tauri-build generates in
///   gen/schemas/acl-manifests.json for the tauri version in Cargo.lock.
#[test]
fn test_frontend_window_calls_are_allowed_by_the_capability() {
    let capability: serde_json::Value = serde_json::from_str(
        &fs::read_to_string("capabilities/default.json")
            .expect("Failed to read capabilities/default.json"),
    )
    .expect("Failed to parse capabilities/default.json");
    let granted: Vec<&str> = capability["permissions"]
        .as_array()
        .expect("capability permissions is not an array")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    let manifests: serde_json::Value = serde_json::from_str(
        &fs::read_to_string("gen/schemas/acl-manifests.json")
            .expect("Failed to read the ACL manifest that tauri-build generates"),
    )
    .expect("Failed to parse gen/schemas/acl-manifests.json");
    let window_manifest = &manifests["core:window"];
    let core_default_sets = manifests["core"]["default_permission"]["permissions"]
        .as_array()
        .expect("core default permission set");
    assert!(
        core_default_sets.contains(&serde_json::json!("core:window:default")),
        "core:default is expected to grant core:window:default"
    );
    let window_defaults = window_manifest["default_permission"]["permissions"]
        .as_array()
        .expect("core:window default permission set");

    let mut called = Vec::new();
    for path in frontend_js_files() {
        let source = fs::read_to_string(&path).expect("Failed to read a frontend script");
        for other_window_api in [
            "getCurrentWebviewWindow",
            "getAllWindows",
            "getByLabel",
            "getFocusedWindow",
            "__TAURI__.webviewWindow",
        ] {
            assert!(
                !source.contains(other_window_api),
                "{} uses {other_window_api}; extend this test to cover the permissions it needs",
                path.display()
            );
        }
        for method in current_window_method_calls(&source) {
            called.push((path.display().to_string(), method));
        }
    }
    assert!(
        called.iter().any(|(_, method)| method == "hide"),
        "the setup window's close button hides its window: {called:?}"
    );

    for (path, method) in &called {
        let permission = format!("allow-{}", split_camel_case(method, '-'));
        let command = split_camel_case(method, '_');
        let allowed_commands = window_manifest["permissions"][&permission]["commands"]["allow"]
            .as_array()
            .unwrap_or_else(|| {
                panic!(
                    "{path}: {method}() has no window permission {permission}; if it is an \
                     event helper such as onCloseRequested, extend this test for its permissions"
                )
            });
        assert!(
            allowed_commands.contains(&serde_json::json!(command)),
            "{path}: core:window:{permission} does not allow the {command} command"
        );
        let explicit = granted.contains(&format!("core:window:{permission}").as_str());
        let by_core_default = granted.contains(&"core:default")
            && window_defaults.contains(&serde_json::json!(permission));
        assert!(
            explicit || by_core_default,
            "{path}: {method}() needs core:window:{permission} in capabilities/default.json"
        );
    }

    // Every explicit window grant is used by a script, so the webviews hold no window power
    // that nothing in them needs.
    for permission in granted
        .iter()
        .filter(|permission| permission.starts_with("core:window:"))
    {
        assert!(
            called.iter().any(|(_, method)| {
                **permission == format!("core:window:allow-{}", split_camel_case(method, '-'))
            }),
            "{permission} is granted but no frontend script calls it; remove it from capabilities/default.json"
        );
    }
}

#[test]
fn test_overlay_and_ocr_stack_stays_removed() {
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");
    let cargo_toml = fs::read_to_string("Cargo.toml").expect("Failed to read Cargo.toml");

    for removed_module in ["pub mod overlay;", "pub mod ocr;", "pub mod utils;"] {
        assert!(
            !lib_rs.contains(removed_module),
            "The legacy overlay/OCR stack must stay removed: {removed_module}"
        );
    }
    assert!(
        !lib_rs.contains("OVERLAY_LABEL") && !lib_rs.contains("run_ocr_on_target"),
        "The backend must not keep overlay window handling or OCR commands"
    );
    assert!(
        !cargo_toml.contains("Media_Ocr") && !cargo_toml.contains("ollama-rs"),
        "Overlay-only and unused dependencies must stay out of Cargo.toml"
    );
    for removed_frontend_file in [
        "../src/index.html",
        "../src/main.js",
        "../src/overlay-region-manager.js",
        "../src/overlay-harness.html",
    ] {
        assert!(
            !Path::new(removed_frontend_file).exists(),
            "The overlay frontend must stay removed: {removed_frontend_file}"
        );
    }
}

#[test]
fn test_runtime_setup_is_user_triggered_from_control_center_only() {
    let control_center_js = control_center_js();
    let setup_js = fs::read_to_string("../src/setup.js").expect("Failed to read setup.js");

    assert_eq!(
        control_center_js
            .matches("open_runtime_setup_window")
            .count(),
        1,
        "Control Center should expose one explicit Open Setup command"
    );
    assert!(
        control_center_js.contains(
            "document.querySelector(\"#btn-open-setup\").addEventListener(\"click\", openSetup);"
        ),
        "Open Setup must stay wired to the user-triggered Control Center button"
    );
    assert!(
        !setup_js.contains("open_runtime_setup_window"),
        "Only the Control Center may open Local AI Setup"
    );
}

#[test]
fn test_model_runtime_status_uses_typed_readiness_and_start_is_not_setup() {
    let control_center_js = control_center_js();
    let control_center_html = fs::read_to_string("../src/control-center.html")
        .expect("Failed to read control-center.html");

    assert!(
        control_center_js.contains("get_runtime_readiness"),
        "Dashboard and Model page should use the typed runtime readiness command"
    );
    assert!(
        control_center_js.contains("start_installed_runtime"),
        "Start Runtime must invoke the non-installing runtime start command"
    );
    assert!(
        !control_center_js.contains("start_runtime_setup"),
        "Control Center must not wire refresh/start controls to setup or download"
    );
    assert!(
        control_center_js
            .contains("reconnectBtn.addEventListener(\"click\", startInstalledRuntime);"),
        "Start Runtime button should be wired to the installed-runtime action"
    );
    assert!(
        control_center_html.contains(
            "<button id=\"btn-reconnect\" class=\"cc-btn cc-btn-primary hidden\" type=\"button\" data-i18n=\"ai.action.start\">เริ่ม AI ตอนนี้</button>"
        ) && control_center_js.contains("start: \"Start the AI now\","),
        "The button label should make the runtime-start action explicit in Thai and English"
    );
}

#[test]
fn test_primary_workflow_cleanup_removes_runtime_overlay_surfaces() {
    let control_center_js = control_center_js();
    let control_center_html = fs::read_to_string("../src/control-center.html")
        .expect("Failed to read control-center.html");
    let styles = fs::read_to_string("../src/styles.css").expect("Failed to read styles.css");

    let (primary_nav, _) = control_center_html
        .split_once("</nav>")
        .expect("The icon rail navigation should be present");

    assert!(
        !primary_nav.contains("data-page=\"overlay\""),
        "Runtime Overlay should not remain in primary navigation"
    );
    assert!(
        !primary_nav.contains("data-page=\"diagnostics\""),
        "Support Diagnostics should not remain in primary navigation"
    );
    assert!(
        !primary_nav.contains("data-page=\"glossary\""),
        "Placeholder Glossary page should not remain in primary navigation"
    );
    assert!(
        control_center_html.contains("data-page=\"developer\"")
            && control_center_html.contains("id=\"page-developer\"")
            && control_center_html.contains("id=\"developer-local-chat\"")
            && control_center_html.contains("id=\"developer-cloud-chat\""),
        "The developer-mode Developer page should expose the local and cloud chat tests"
    );
    assert!(
        !control_center_html.contains("id=\"page-diagnostics\"")
            && !control_center_html.contains("data-page=\"diagnostics\"")
            && control_center_html.contains("id=\"btn-copy-diag\""),
        "The legacy OCR Support Diagnostics page stays removed; Copy Diagnostics is the support surface"
    );
    assert!(
        !control_center_html.contains("Runtime Overlay")
            && !control_center_html.contains("Runtime Overlay Fallback")
            && !control_center_html.contains("id=\"page-overlay\"")
            && !control_center_html.contains("id=\"btn-auto-detect\"")
            && !control_center_html.contains("id=\"game-candidate-list\"")
            && !control_center_html.contains("id=\"overlay-apply-btn\""),
        "Old Runtime Overlay and live window fallback UI should be removed from Control Center HTML"
    );
    assert!(
        !control_center_js.contains("refreshGameCandidates")
            && !control_center_js.contains("attachToGame")
            && !control_center_js.contains("sharedGameScan")
            && !control_center_js.contains("auto-detect-toggle")
            && !styles.contains("cc-candidate-item")
            && !styles.contains("cc-advanced-panel"),
        "Old Runtime Overlay scan/attach UI plumbing should be removed from Control Center assets"
    );
    assert!(
        control_center_js.contains("runK4PrimaryAction")
            && control_center_html.contains(r#"id="dashboard-k4-run""#)
            && !control_center_js.contains("Please attach to a game first."),
        "Dashboard K4 run center should be the primary workflow instead of removed attach/start overlay flow"
    );
    assert!(
        !control_center_js.contains("setDiag(")
            && !control_center_js.contains("get_window_state")
            && !control_center_js.contains("Attached Game")
            && control_center_js.contains("diagnosticsReportText(")
            && control_center_js.contains("window.__TAURI__.app.getVersion()"),
        "Copy Diagnostics must report real current state instead of the legacy OCR diagnostics writer"
    );
}

#[test]
fn test_windows_app_subsystem_hides_debug_console_window() {
    let main_rs = fs::read_to_string("src/main.rs").expect("Failed to read main.rs");

    assert!(
        main_rs.contains("#![cfg_attr(windows, windows_subsystem = \"windows\")]"),
        "Windows app builds should not show a separate console window"
    );
    assert!(
        !main_rs.contains("not(debug_assertions), windows_subsystem"),
        "Debug launches should use the same no-console app subsystem as release launches"
    );
}

#[test]
fn test_setup_cancel_keeps_app_visible_if_control_center_focus_fails() {
    let setup_js = fs::read_to_string("../src/setup.js").expect("Failed to read setup.js");
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");

    let focus_call = setup_js
        .find("await invoke(\"show_control_center\")")
        .expect("setup cancel must request Control Center focus");
    let hide_call = setup_js
        .find("await appWindow.hide()")
        .expect("setup cancel should hide setup after returning to Control Center");

    assert!(
        focus_call < hide_call,
        "setup must request Control Center focus before hiding itself"
    );
    let i18n_js = fs::read_to_string("../src/i18n.js").expect("Failed to read i18n.js");
    assert!(
        setup_js.contains("windowNoticeKey = \"aiSetup.returnFailed\";")
            && i18n_js.contains(
                "returnFailed: \"Kotone's main window could not be opened, so this window stays open.\","
            ),
        "setup should remain visible when Control Center focus cannot be restored"
    );
    assert!(
        lib_rs.contains("CONTROL_CENTER_MISSING"),
        "Rust show_control_center command must report a missing Control Center"
    );
    assert!(
        lib_rs.contains("if show_control_center_window(&app_for_setup_close).is_ok()"),
        "native setup close must hide setup only after Control Center is shown"
    );
}

#[test]
fn test_asset_manifest_matches_existing_files() {
    // Read manifest.json and verify all files in artwork exist in assets/
    let manifest_str =
        fs::read_to_string("../assets/manifest.json").expect("Failed to read manifest.json");
    let manifest: serde_json::Value =
        serde_json::from_str(&manifest_str).expect("Failed to parse manifest.json");

    let artwork = manifest["artwork"]
        .as_object()
        .expect("artwork config is not an object");

    for (key, filename_val) in artwork {
        let filename = filename_val.as_str().expect("filename is not a string");
        let path = Path::new("../assets").join(filename);
        assert!(
            path.exists(),
            "Asset file for '{}' (path: {:?}) does not exist!",
            key,
            path
        );
    }
}

#[test]
fn test_window_artwork_is_served_with_the_frontend() {
    let setup_js = fs::read_to_string("../src/setup.js").expect("Failed to read setup.js");
    let setup_html = fs::read_to_string("../src/setup.html").expect("Failed to read setup.html");
    let control_center_html = fs::read_to_string("../src/control-center.html")
        .expect("Failed to read control-center.html");
    let companion_js = fs::read_to_string("../src/control-center/kotone-companion.js")
        .expect("Failed to read kotone-companion.js");
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");

    // Kotone's poses, in the setup window as in the Control Center, come from the companion.
    assert!(
        setup_js.contains(
            "import { renderKotoneCompanion } from \"./control-center/kotone-companion.js\";"
        ) && companion_js.contains("const POSE_FOLDER = \"assets/ui\";"),
        "The setup window must show Kotone's poses through the shared companion"
    );
    let pose_files: Vec<String> = companion_js
        .split('"')
        .filter(|part| part.starts_with("kotone-") && part.ends_with(".webp"))
        .map(|part| format!("assets/ui/{part}"))
        .collect();
    let referenced: Vec<String> = setup_js
        .split('"')
        .chain(setup_html.split('"'))
        .chain(control_center_html.split('"'))
        .filter(|part| part.starts_with("assets/ui/") && part.ends_with(".webp"))
        .map(String::from)
        .chain(pose_files)
        .collect();
    assert!(
        referenced.len() >= 7,
        "The setup window and the Control Center must load their artwork from src/assets/ui"
    );
    for asset in referenced {
        assert!(
            Path::new("../src").join(&asset).is_file(),
            "Artwork '{asset}' referenced by the windows is missing from src/"
        );
    }
    assert!(
        !setup_js.contains("resolve_asset_path")
            && !setup_js.contains("convertFileSrc")
            && !control_center_js().contains("resolve_asset_path")
            && !lib_rs.contains("fn resolve_asset_path"),
        "Window artwork must be served with the frontend, not read from disk; the asset protocol only serves copied game covers"
    );
}

#[test]
fn test_asset_protocol_serves_only_the_game_cover_folder() {
    let conf_str = fs::read_to_string("tauri.conf.json").expect("Failed to read tauri.conf.json");
    let conf: serde_json::Value =
        serde_json::from_str(&conf_str).expect("Failed to parse tauri.conf.json");
    let cargo_toml = fs::read_to_string("Cargo.toml").expect("Failed to read Cargo.toml");
    let security = &conf["app"]["security"];

    assert_eq!(
        security["assetProtocol"],
        serde_json::json!({
            "enable": true,
            "scope": [format!("$APPLOCALDATA/{}/*", crate::game_covers::COVERS_DIR_NAME)]
        }),
        "The asset protocol may only serve the files directly inside the covers folder"
    );
    assert!(
        cargo_toml.contains("\"protocol-asset\""),
        "The scoped asset protocol needs the tauri protocol-asset feature"
    );
    assert_eq!(
        security["csp"].as_str(),
        Some(
            "default-src 'self'; script-src 'self'; style-src 'self'; \
             img-src 'self' data: asset: http://asset.localhost; font-src 'self'; \
             connect-src ipc: http://ipc.localhost; object-src 'none'; base-uri 'none'; \
             form-action 'none'"
        ),
        "Only images may come from the asset protocol; scripts and styles stay same-origin"
    );
}

#[test]
fn test_inline_style_guard_flags_style_attributes_only_in_markup_strings() {
    let flagged = |source: &str| {
        JsLiteralScanner::literals(source)
            .iter()
            .any(|literal| has_inline_style_attribute(literal))
    };
    for source in [
        r#"el.innerHTML = '<div style="color:red">';"#,
        r#"el.innerHTML = "<span class='x' style='width:1px'></span>";"#,
        "el.innerHTML = `<p style=${width}>`;",
        "el.innerHTML = `<p>${`<b style=\"x\">`}</p>`;",
        r#"const attribute = "style=" + value;"#,
    ] {
        assert!(flagged(source), "must be flagged: {source}");
    }
    for source in [
        r#"el.style.width = "10px";"#,
        "el.style = value;",
        r#"el.dataset.x = "data-style=1";"#,
        "// a comment may say <div style=\"x\">",
        "/* style=\"x\" */ const a = 1;",
        r#"const pattern = /"style="/; const b = "plain";"#,
        r#"return /" style="/.test(text);"#,
    ] {
        assert!(!flagged(source), "must not be flagged: {source}");
    }
    assert!(has_inline_style_attribute(
        "<div class=\"a\"\n  style=\"b\">"
    ));
    assert!(!has_inline_style_attribute(
        "<link rel=\"stylesheet\" href=\"styles.css\">"
    ));
}

#[test]
fn test_frontend_markup_has_no_inline_style_attributes() {
    let mut offenders = Vec::new();
    for entry in fs::read_dir("../src").expect("Failed to read the frontend source folder") {
        let path = entry
            .expect("Failed to read a frontend source entry")
            .path();
        if path
            .extension()
            .is_some_and(|extension| extension == "html")
        {
            let html = fs::read_to_string(&path).expect("Failed to read a frontend page");
            for (index, line) in html.lines().enumerate() {
                if has_inline_style_attribute(line) {
                    offenders.push(format!("{}:{}", path.display(), index + 1));
                }
            }
        }
    }
    for path in frontend_js_files() {
        let source = fs::read_to_string(&path).expect("Failed to read a frontend script");
        for literal in JsLiteralScanner::literals(&source) {
            if has_inline_style_attribute(&literal) {
                offenders.push(format!("{}: {literal:?}", path.display()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "CSP style-src 'self' blocks inline style attributes; use a class or set element.style from script: {offenders:?}"
    );
}

#[test]
fn test_runtime_manifest_uses_pinned_official_repo() {
    // Verify runtime manifest URL points to the official ggml-org repo with correct tag
    let expected_url_prefix = "https://github.com/ggml-org/llama.cpp/releases/download/b9839/";
    let expected_filename = "llama-b9839-bin-win-vulkan-x64.zip";

    // Read runtime.rs to verify URL prefix and filename
    let runtime_src =
        fs::read_to_string("src/translator/runtime.rs").expect("Failed to read runtime.rs");
    assert!(runtime_src.contains(expected_url_prefix));
    assert!(runtime_src.contains(expected_filename));
    assert!(
        !runtime_src.contains("llama-b9839-bin-win-cpu-x64.zip"),
        "The CPU-only runtime build must no longer be pinned"
    );
}

#[test]
fn test_gemma_model_manifest_exact_filename() {
    // Model manifest path points to exact filename
    let base = Path::new("C:\\tmp");
    let model_path = get_model_path(base);
    assert_eq!(
        model_path.file_name().unwrap().to_str(),
        Some("gemma-4-E4B-it-Q4_K_M.gguf")
    );
}

#[test]
fn test_model_path_helper_accepts_descriptor_ids_and_keeps_gemma_default() {
    let base = Path::new("C:\\tmp");

    let qwen_path = get_model_path_for_id(base, "qwen3-5-4b-q4-k-m")
        .expect("qwen model id should be a safe runtime filename");
    assert_eq!(
        qwen_path.file_name().unwrap().to_str(),
        Some("qwen3-5-4b-q4-k-m.gguf")
    );
    assert!(
        qwen_path.ends_with(
            Path::new("models")
                .join("qwen3-5-4b-q4-k-m")
                .join("qwen3-5-4b-q4-k-m.gguf")
        ),
        "model files must be organized under a per-model folder"
    );

    let gemma_default_path = get_model_path(base);
    assert_eq!(
        gemma_default_path.file_name().unwrap().to_str(),
        Some("gemma-4-E4B-it-Q4_K_M.gguf")
    );
    assert!(
        gemma_default_path.ends_with(
            Path::new("models")
                .join("gemma-4-E4B-it-Q4_K_M")
                .join("gemma-4-E4B-it-Q4_K_M.gguf")
        ),
        "default model path must use the organized per-model folder too"
    );

    let previous_default_path = get_model_path_for_id(base, "gemma-4-E2B-it-Q4_K_M")
        .expect("the previous default Gemma id stays a valid model id");
    assert!(
        previous_default_path.ends_with(
            Path::new("models")
                .join("gemma-4-E2B-it-Q4_K_M")
                .join("gemma-4-E2B-it-Q4_K_M.gguf")
        ),
        "existing Gemma 4 E2B installs must keep their model path"
    );
}

#[test]
fn test_model_path_helper_rejects_unsafe_ids() {
    let base = Path::new("C:\\tmp");
    for model_id in ["", " ", ".", "..", "nested/model", "nested\\model"] {
        assert!(
            get_model_path_for_id(base, model_id).is_err(),
            "model id {:?} must not become a local filename",
            model_id
        );
    }
}

#[test]
fn test_installed_model_path_keeps_legacy_final_file_readable() {
    let base =
        std::env::temp_dir().join(format!("kotone_legacy_model_path_{}", std::process::id()));
    let runtime_dir = base.join("ai_runtime");
    fs::create_dir_all(&runtime_dir).expect("create runtime dir");
    let legacy_model_path = runtime_dir.join("qwen3-5-4b-q4-k-m.gguf");
    fs::write(&legacy_model_path, b"legacy").expect("write legacy model");

    let installed = get_installed_model_path_for_id(&base, "qwen3-5-4b-q4-k-m")
        .expect("legacy model id should be valid");

    assert_eq!(installed, legacy_model_path);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn test_model_page_primary_ui_has_no_visible_catalog_audit_panel() {
    let html = fs::read_to_string("../src/control-center.html")
        .expect("Failed to read control-center.html");

    assert!(
        !html.contains("Local Model Catalog"),
        "Model page must not show the old audit/catalog panel title"
    );
    assert!(
        !html.contains("model-active-detail"),
        "Active-model audit detail must not be a primary Model page block"
    );
    assert!(
        !html.contains("model-runtime-status-list"),
        "Runtime audit details belong in diagnostics, not the primary Model page"
    );
}

#[test]
fn test_model_picker_uses_compact_listbox_and_selected_model_status() {
    let js = control_center_js();
    let css = fs::read_to_string("../src/styles.css").expect("Failed to read styles.css");

    assert!(
        !js.contains("document.createElement(\"select\")"),
        "Model picker must not use a native select because the Windows popup renders white"
    );
    assert!(
        js.contains("model-selector-listbox")
            && js.contains("cc-model-picker-button")
            && js.contains("aria-selected")
            && js.contains("selectSetupModel")
            && js.contains("get_model_runtime_status_for_model"),
        "Model picker must stay compact while refreshing runtime status for the selected model"
    );
    assert!(
        !js.contains("renderModelCard")
            && !css.contains(".cc-model-card-list")
            && !css.contains(".cc-model-card-actions"),
        "Model picker must not render the cluttered multi-card selection list"
    );
    assert!(
        css.contains(".cc-model-picker") && css.contains(".cc-model-listbox"),
        "Compact model picker styles must be present"
    );
}

#[test]
fn test_model_picker_supports_local_none_and_single_active_source_reset() {
    let js = control_center_js();
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");
    let runtime_rs =
        fs::read_to_string("src/translator/runtime.rs").expect("Failed to read runtime.rs");

    assert!(
        !js.contains("model-option-none")
            && js.contains("|| installableModels.find((model) => model.model_id === persistedModelId)")
            && js.contains("activeModelId = normalizeActiveModelSelection(activePayload).model_id;")
            && !js.contains("invoke(\"set_active_model\", { modelId: persistedModelId")
            && js.contains("Choosing another model stops the running local AI."),
        "The AI page must name the persisted model that translations use, without a None option, and must not activate a local model by showing it"
    );
    assert!(
        js.contains("activeAiSource.source_kind === \"cloud\"")
            && js.contains("renderCloudRuntimeState()")
            && js.contains("label.textContent = activeAiSourceLabel(source);")
            && js.contains("data-cloud-model-select")
            && js.contains("selectCloudModel(providerKind, select.value)"),
        "The active AI source stays a separate developer fact, and the developer cloud cards can still set or clear it"
    );
    assert!(
        js.contains("await invoke(\"set_active_cloud_model\", { providerKind, modelId })")
            && js.contains("await invoke(\"clear_active_ai_source\")")
            && js.contains("renderAllCloudModelSelects()")
            && js.contains("await refreshModelStatus()"),
        "Cloud selection must use the active-source commands and refresh every provider/local status together"
    );
    assert!(
        js.contains("!isInstallableSetupModel(selectedModel)")
            && js.contains("setOptionalTranslatedMessage(NOTICE_SELECTOR, \"ai.notice.chooseModelFirst\");")
            && js.contains("chooseModelFirst: \"Choose an AI model from the list first.\",")
            && js.contains("await invoke(\"set_active_model\", { modelId: selectedModel.model_id })")
            && js.contains("await invoke(\"start_installed_runtime\")"),
        "Start Runtime must wait for an installable local model and persist it as the active local model before starting local runtime"
    );
    assert!(
        js.contains("await invoke(\"set_active_model\", { modelId: model.model_id })")
            && js.contains("activeModelId = model.model_id;")
            && js.contains("await readChosenRuntimeStatus(requestId);"),
        "Selecting a local setup model must persist the active model selection before refreshing runtime status"
    );
    assert!(
        lib_rs.contains("fn shutdown_owned_local_runtime(state: &AppState) -> Result<(), String>")
            && lib_rs.contains("state.server_process")
            && lib_rs.contains("state.server_identity")
            && lib_rs.contains("state.client")
            && lib_rs.contains("clear_runtime_setup_model_id(state)?"),
        "Backend source reset must clear owned runtime process, identity, client, and setup model state"
    );
    assert!(
        lib_rs.contains("fn clear_active_ai_source")
            && lib_rs.contains("fn clear_ai_source(state: &AppState)")
            && lib_rs.contains("shutdown_owned_local_runtime(state)?")
            && lib_rs.contains("set_active_ai_source(state, ActiveAiSource::None)")
            && lib_rs.contains("fn set_active_cloud_model")
            && lib_rs.contains("fn select_cloud_model(")
            && lib_rs.contains("ActiveAiSource::Cloud"),
        "Clearing source and selecting cloud must route through the same backend active-source reset path"
    );
    let start_owned_runtime = lib_rs
        .split("async fn start_owned_runtime_for_model(")
        .nth(1)
        .and_then(|rest| rest.split("\n}").next())
        .expect("start_owned_runtime_for_model body");
    let position = |needle: &str| start_owned_runtime.find(needle);
    let healthy_start =
        position("translator::runtime::start_healthy_llama_server_with_cpu_fallback(");
    let publish = position("publish_owned_local_runtime(&state, server, session, false)?;");
    let local_active = position("ActiveAiSource::Local {");
    assert!(
        healthy_start.is_some()
            && healthy_start < publish
            && publish < local_active
            && runtime_rs.contains("if let Err(error) = wait_for_llama_ready(&mut server).await {")
            && runtime_rs.contains("shutdown_llama_server(&mut server.child, server.job);"),
        "Local must become active only after the runtime health gate passes"
    );
}

#[test]
fn test_chat_test_supports_markdown_memory_stop_edit_and_kotone_mode() {
    let html = fs::read_to_string("../src/control-center.html")
        .expect("Failed to read control-center.html");
    let js = control_center_js();
    let css = fs::read_to_string("../src/styles.css").expect("Failed to read styles.css");
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");
    let cloud_rs = fs::read_to_string("src/cloud_provider_smoke.rs")
        .expect("Failed to read cloud_provider_smoke.rs");

    assert!(
        html.contains("id=\"chat-test-stop\"")
            && html.contains("id=\"cloud-chat-test-stop\"")
            && html.contains("id=\"chat-test-reset\"")
            && html.contains("id=\"cloud-chat-test-reset\"")
            && html.contains("id=\"chat-test-kotone-mode\"")
            && html.contains("id=\"cloud-chat-test-kotone-mode\"")
            && html.contains("<textarea id=\"chat-test-input\"")
            && html.contains("<textarea id=\"cloud-chat-test-input\""),
        "Local and cloud chat-test pages must expose Stop, Reset, Kotone mode, and multiline Markdown-capable input"
    );
    assert!(
        js.contains("CHAT_CONTEXT_MESSAGE_LIMIT")
            && js.contains("Session-only conversation context")
            && js.contains("Plain chat-test mode is active.")
            && js.contains("Do not introduce yourself as Kotone")
            && js.contains("assets/kotone_status_idle.png")
            && js.contains("renderChatMarkdown")
            && js.contains("editChatMessage")
            && js.contains("stopChatTest")
            && js.contains("KOTONE_CHAT_BIO")
            && js.contains("kotoneLocked")
            && js.contains("if (!session.kotoneLocked) session.kotoneLocked = true")
            && js.contains("cancel_chat_test_request"),
        "Chat test frontend must keep bounded session memory, render Markdown, support edit/checkpoint restore, stop streaming, and lock Kotone mode until reset"
    );
    assert!(
        css.contains(".cc-chat-message-body pre")
            && css.contains(".cc-chat-action")
            && css.contains(".cc-chat-mode-row"),
        "Chat test styles must cover Markdown blocks, edit actions, and Kotone/reset controls"
    );
    assert!(
        lib_rs.contains("chat_test_requests: Mutex<HashMap<String, CancellationToken>>")
            && lib_rs.contains("fn register_chat_test_request")
            && lib_rs.contains("fn cancel_chat_test_request")
            && lib_rs.contains("Some(&cancel_token)")
            && lib_rs.contains("request_id: String"),
        "Backend chat-test commands must register cancellable request IDs for both local and cloud streaming"
    );
    assert!(
        lib_rs.contains("fn list_character_metadata")
            && lib_rs.contains("fn upsert_character_metadata")
            && lib_rs.contains("fn refresh_character_metadata_from_profile")
            && lib_rs.contains("propose_character_metadata_from_units")
            && lib_rs.contains("bio_th")
            && lib_rs.contains("personality_th")
            && lib_rs.contains("analysis_confidence")
            && lib_rs.contains("evidence_count")
            && lib_rs.contains("list_character_metadata,")
            && lib_rs.contains("upsert_character_metadata,")
            && lib_rs.contains("refresh_character_metadata_from_profile,"),
        "Character metadata must expose a wired command path for K6 review instead of only creating a SQLite table"
    );
    assert!(
        html.contains(r#"data-page="library""#)
            && html.contains(r#"id="page-library""#)
            && html.matches(r#"id="page-library""#).count() == 1
            && html.matches(r#"id="page-game""#).count() == 1
            && html.contains(
                r#"data-page="library" data-rail-section="library" aria-current="page" aria-label="คลังเกม" data-i18n-aria-label="nav.library""#
            )
            && !html.contains(r#"id="page-history""#)
            && !html.contains(r#"id="page-dashboard""#)
            && !html.contains(r#"id="page-translation""#)
            && !html.contains("analysis-overlay")
            && !html.contains("analysis-preferred-mode")
            && !html.contains(r#"data-action="update""#)
            && !html.contains(r#"data-action="relink""#)
            && !html.contains(r#"data-action="duplicate""#)
            && js.contains("refreshCharacterMetadata")
            && js.contains("refreshTranslationHistory")
            && js.contains("refreshGameLibrary")
            && js.contains("get_translation_job_progress")
            && js.contains("renderCharacterReviewPanel")
            && html.contains(r#"id="game-characters""#)
            && js.contains("CHARACTER_PAGE_SIZE = 5")
            && js.contains("function importantCharacterRows")
            && js.contains("Number(right.evidence_count || 0) - Number(left.evidence_count || 0)")
            && js.contains("get_game_profile_patch_marker_status")
            && js.contains("get_k4_static_patch_artifact_status")
            && js.contains("marker: patchMarkerStatusByProfileId.get(profileId)")
            && js.contains("cc-character-pager")
            && js.contains("character.thaiName")
            && js.contains("character.gender")
            && js.contains("await analyzeSelectedInstallation()")
            && js.contains("upsert_character_metadata")
            && js.contains("navigateTo(\"game\")")
            && html.contains(r#"id="translation-history-list""#)
            && html.contains(r#"id="translation-history-status""#)
            && css.contains(".cc-character-item")
            && css.contains(".cc-character-pager"),
        "Saved games must live in Library cards whose state reads the patch marker, and the Game page must hold the game's Character Review and translation job history, without the retired Dashboard, Library & History and Translation pages, overlay save controls, or unused advanced profile buttons"
    );
    assert!(
        html.contains(r#"id="game-setup-checklist""#)
            && html.contains(r#"id="target-lang-select""#)
            && !html.contains(r#"id="dashboard-preflight""#)
            && !html.contains(r#"id="status-ocr""#)
            && !html.contains(r#"id="status-hwnd""#)
            && !html.contains(r#"id="status-capture""#)
            && !html.contains(r#"id="status-queue""#)
            && !html.contains(r#"id="source-lang-select""#)
            && !html.contains(r#"id="status-src-lang""#)
            && !html.contains(r#"id="preflight-source-language""#)
            && !html.contains(r#"id="k4-model-gate-reasons""#)
            && !html.contains(r#"id="k4-pipeline-stage-list""#)
            && !html.contains(r#"id="k4-pipeline-blockers""#)
            && !html.contains(r#"id="btn-start-translation""#)
            && js.contains("renderSetupChecklist")
            && js.contains("setupChecklistItems({")
            && js.contains("problem: \"setup.state.problem\",")
            && js.contains("loadDashboardModelRuntimeStatus")
            && js.contains("get_model_runtime_status")
            && js.contains("running: hasLoadedRuntimeModel(modelRuntimeStatus),")
            && js.contains("return engineReadiness(k4PipelineStatus?.translation_engine, k4PipelineStatus?.model_runtime_gate);")
            && js.contains("selectedTargetLanguage()")
            && js.contains("targetLanguage: selectedTargetLanguage(),")
            && js.contains("setTranslatedText(button, GAME_CARD_ACTION_LABEL_KEYS[control.action]);")
            && js.contains("return k4CanPlayFromMarkerStatus(activePatchMarkerStatus(), {")
            && js.contains("jobId: k4ActiveJob?.job_id || null,")
            && js.contains("k4CanPlayFromMarkerStatus")
            && js.contains("await refreshPatchMarkerStatuses([activeGameProfile])")
            && js.contains("label.textContent = activeAiSourceLabel(source);")
            && js.contains("targetLanguage: selectedTargetLanguage()")
            && lib_rs.contains("get_game_profile_patch_marker_status")
            && lib_rs.contains("get_k4_static_patch_artifact_status")
            && lib_rs.contains("fn normalize_k4_target_language")
            && lib_rs.contains("scan_source_capability_for_target_language")
            && lib_rs.contains("target_language: target_language.to_string()"),
        "The setup checklist and K4 commands must use the selected target language, remove stale source auto-detect UI, and surface current local/cloud runtime state"
    );
    assert!(
        cloud_rs.contains("\"max_completion_tokens\"")
            && cloud_rs.contains("openai_compatible_token_limit_key")
            && cloud_rs.contains("chat_test_cancelled"),
        "OpenAI chat-test payload must use max_completion_tokens and preserve cancellation handling"
    );
    assert!(
        js.contains("runActiveCloudHeartbeat")
            && js.contains("Cloud heartbeat OK")
            && js.contains("renderCloudRuntimeState"),
        "Model & Runtime must show a cloud heartbeat/status surface for the selected cloud model"
    );
    assert!(
        js.contains("setCloudKeyEntryVisible")
            && js.contains("row.classList.toggle(\"hidden\", !visible)")
            && js.contains("saveBtn.classList.toggle(\"hidden\", !visible)")
            && !js.contains("discardFailedSavedCloudProviderKey")
            && js.matches("invoke(\"remove_cloud_provider_api_key\"").count() == 2
            && js.contains("\"engine.gemini.remove\", () => void removeKey()")
            && cloud_rs.contains("CloudProviderAuthStatus::Unverified")
            && cloud_rs.contains("format!(\"...{}\", take_last_chars(&chars, 3))"),
        "Configured cloud keys must hide the entry field, be removed only by the user's Remove actions on the AI and Developer pages, and expose only the last three key characters"
    );
}

#[test]
fn test_k4_dashboard_run_center_owns_static_patch_controls() {
    let html = fs::read_to_string("../src/control-center.html")
        .expect("Failed to read control-center.html");
    let js = control_center_js();
    let css = fs::read_to_string("../src/styles.css").expect("Failed to read styles.css");
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");
    let cache_rs = fs::read_to_string("src/translator/cache.rs").expect("Failed to read cache.rs");
    let translation_job_rs =
        fs::read_to_string("src/translation_job.rs").expect("Failed to read translation_job.rs");
    let client_rs =
        fs::read_to_string("src/translator/client.rs").expect("Failed to read client.rs");
    let runtime_rs =
        fs::read_to_string("src/translator/runtime.rs").expect("Failed to read runtime.rs");
    let model_catalog_rs = fs::read_to_string("src/translator/model_catalog.rs")
        .expect("Failed to read model_catalog.rs");

    assert!(
        html.contains(r#"id="dashboard-k4-run""#)
            && html.contains(r#"id="btn-k4-primary""#)
            && html.contains(r#"id="btn-translate-rest""#)
            && !html.contains(r#"id="btn-k4-cancel""#)
            && !html.contains(r#"id="btn-wizard-stop""#)
            && fs::read_to_string("../src/control-center/game-card-state.js")
                .expect("Failed to read game-card-state.js")
                .contains(r#"pause: "gameCard.action.pause","#)
            && html.contains(r#"id="btn-k4-dry-run""#)
            && html.contains(r#"id="btn-k4-apply""#)
            && html.contains(r#"id="btn-k4-verify""#)
            && html.contains(r#"id="btn-k4-remove""#)
            && !html.contains(r#"id="btn-k4-play""#)
            && fs::read_to_string("../src/control-center/game-card-state.js")
                .expect("Failed to read game-card-state.js")
                .contains(r#"play: "gameCard.action.play","#)
            && fs::read_to_string("../src/i18n.js")
                .expect("Failed to read i18n.js")
                .contains(r#"play: "Play","#),
        "Dashboard must expose the real K4 run controls required by K4_Part_2, with Play and Pause offered once through the primary action and no second Stop that only pauses"
    );
    assert!(
        html.contains(r#"id="game-setup-checklist""#)
            && html.contains(r#"<div id="translation-developer" class="hidden" data-developer-only>"#)
            && html.contains(r#"id="k4-run-progress-label""#)
            && html.contains(r#"class="cc-run-proof-controls""#)
            && html.contains(r#"<summary data-i18n="run.patchProof">"#)
            && fs::read_to_string("../src/i18n.js")
                .expect("Failed to read i18n.js")
                .contains(r#"patchProof: "Advanced patch proof","#)
            && !html.contains(r#"id="btn-refresh-k4-pipeline""#)
            && css.contains(".cc-dashboard-workbench")
            && css.contains(".cc-run-actions")
            && css.contains(".cc-run-proof-controls"),
        "The setup checklist and developer-only proof controls must stay tucked away and leave primary space for the translation run controls"
    );
    assert!(
        !html.contains("k4-pipeline-panel")
            && !html.contains(r#"id="k4-patch-operation-list""#)
            && html.contains(r#"<details class="cc-settings-group cc-support-details">"#),
        "Translation page must not own K4 technical patch controls; manual correction should be tucked away"
    );
    assert!(
        js.contains("runK4PrimaryAction")
            && js.contains("runK4DashboardOperation")
            && js.contains("runTranslationInstall")
            && js.contains("invoke(\"run_k4_translation_install\", {")
            && js.contains("requestK4GenerationControl")
            && js.contains("renderTranslateRestButton")
            && js.contains("k4GenerationControlForBuild")
            && js.contains("ensureCharacterMetadataPreflight")
            && js.contains("ensureK4RunProgressPolling")
            && js.contains("K4_RUN_PROGRESS_POLL_MS")
            && js.contains("lastCommand: { operation: \"build\" }")
            && js.contains("await refreshK4ActiveJob();")
            && js.contains("await refreshDashboard();")
            && js.contains("control_k4_static_generation")
            && js.contains("launch_game_profile")
            && js.contains("k4-generation-progress")
            && js.contains("handleK4GenerationProgress")
            && js.contains("phaseKey: \"progress.phase.translating\", phaseParams: { completed, total }")
            && js.contains("bar.setAttribute(\"aria-valuenow\", String(value));")
            && fs::read_to_string("../src/i18n.js")
                .expect("Failed to read i18n.js")
                .contains(r#"translating: "Translated {completed} of {total} lines","#)
            && js.contains("formatJobHistoryProgress")
            && !js.contains("maxUnits: 3"),
        "Dashboard K4 controls must invoke real backend commands and must not keep the old three-unit proof cap"
    );
    assert!(
        !lib_rs.contains("K4_STATIC_GENERATION_HARD_MAX_UNITS")
            && !lib_rs.contains("K4_GENERATION_UNIT_CAP")
            && lib_rs.contains("max_units.unwrap_or(units.len()).max(1)")
            && lib_rs.contains("const K4_GENERATION_PROGRESS_EVENT: &str = \"k4-generation-progress\"")
            && lib_rs.contains("K4GenerationProgressEvent")
            && lib_rs.contains("emit_k4_generation_progress")
            && lib_rs.contains("k4_generation_requests: Mutex<HashMap<String, K4GenerationRun>>")
            && lib_rs.contains("fn control_k4_static_generation")
            && lib_rs.contains("control_k4_static_generation,")
            && lib_rs.contains("const K4_GENERATION_BATCH_UNITS: usize = 4")
            && lib_rs.contains("propose_character_metadata_from_units(&profile.profile_id, &draft.units)")
            && lib_rs.contains("k4_deterministic_translation_with_character_metadata")
            && lib_rs.contains("group_index_by_text")
            && lib_rs.contains("fn k4_translate_model_items")
            && lib_rs.contains("&request.items,")
            && lib_rs.contains("request.context_tokens,")
            && lib_rs.contains("k4_deterministic_translation_with_character_metadata(")
            && client_rs.contains("return Ok(std::collections::HashMap::new());")
            && lib_rs.contains("upsert_translation_job_unit_results")
            && lib_rs.contains("list_translation_job_unit_results")
            && lib_rs.contains("next_missing_units: Option<usize>")
            && lib_rs.contains("K4_GENERATION_BOUND_CONFLICT")
            && lib_rs.contains("missing_units_left")
            && lib_rs.contains("local_model_unit_fallback_failed")
            && lib_rs.contains("last_error: last.and_then(k4_generation_result_error)")
            && lib_rs.contains("fn k4_deterministic_translation")
            && lib_rs.contains("token_validation::needs_translation(text)")
            && lib_rs.contains("fn launchable_game_executable")
            && lib_rs.contains("fn launch_game_profile")
            && lib_rs.contains("GAME_EXECUTABLE_OUTSIDE_ROOT")
            && lib_rs.contains("launch_game_profile,"),
        "Backend must default K4 generation to the full job without a unit cap, bounded batch fallback, visible progress errors, and launch games only from saved profile executable paths"
    );
    assert!(
        cache_rs.contains("translation_job::migrate_v7_unit_results")
            && cache_rs.contains("upsert_translation_job_unit_results")
            && cache_rs.contains("list_translation_job_unit_results")
            && translation_job_rs.contains("translation_job_unit_results")
            && translation_job_rs.contains("ON CONFLICT(job_id, unit_id)")
            && translation_job_rs.contains("TranslationJobUnitTranslationResult")
            && translation_job_rs.contains("Deserialize"),
        "K4 generation must persist accepted unit checkpoints in SQLite so pause/resume/retry survives a long Heaven run"
    );
    for game_specific in [
        "K4_SHIMOKITAZAWA_TH",
        "k4_model_translation_cleanup",
        "k4_translation_quality_is_acceptable",
        "unnamed dead person",
        "\"shimokitazawa\" =>",
        "\"ryou\" =>",
        "\"sheep\" =>",
        "\"human girl\" =>",
        "\"healthy-looking old man\" =>",
        "\"policeman who died on the job\" =>",
    ] {
        assert!(
            !lib_rs.contains(game_specific),
            "K4 generation must not ship game-specific translation tables: {game_specific}"
        );
    }
    for game_specific in [
        "Shimokitazawa = ชิโมคิตาซาวะ",
        "Ryou = เรียว",
        "sheep = แกะ",
        "proceed = ไปต่อ",
    ] {
        assert!(
            !client_rs.contains(game_specific),
            "Translation prompts must not ship a game-specific glossary: {game_specific}"
        );
    }
    assert!(
        lib_rs.contains("token_validation::validate_frozen_model_output(&item.text, &text)")
            && lib_rs.contains("fn k4_character_metadata_translation")
            && lib_rs.contains("k4_generation_result_is_accepted(&frozen_text_by_unit, result)")
            && client_rs.contains("Write character names in Thai script"),
        "K4 generation must check every model output with the shared validator, take speaker names from character metadata and build only from accepted lines"
    );
    assert!(
        client_rs.contains("pub async fn translate_batch_texts")
            && client_rs.contains("Batch mode: translate every item into natural Thai game text")
            && client_rs.contains("batch_response_token_budget(items)")
            && client_rs.contains("estimated.clamp(512, 2048)")
            && client_rs.contains("BATCH_TRANSLATION_MISSING"),
        "K4 full-game generation must have a bounded batch translation client instead of relying only on one request per unit"
    );
    assert!(
        runtime_rs.contains("VN_TRANSLATION_CONTEXT_TOKENS: u32 = 8_192")
            && runtime_rs.contains("LLAMA_SERVER_TRANSLATION_THREADS: u32 = 8")
            && model_catalog_rs.contains(".min(runtime::VN_TRANSLATION_CONTEXT_TOKENS)")
            && js.contains("optionalString(payload.last_error)"),
        "Qwen K4 runtime must use bounded launch context, higher local CPU thread count, and surface batch/fallback errors in Dashboard progress"
    );
}

#[test]
fn test_k4_mixed_checkpoint_text_is_rejected_by_shared_output_validator() {
    use crate::token_validation::{validate_frozen_model_output, ModelOutputRejection};

    assert_eq!(
        validate_frozen_model_output(
            "Because I am the angel who watches over Shimokitazawa!",
            "เพราะฉันคือเทวทูตผู้ดูแลเขตชิมาโakitazawa!"
        ),
        Err(ModelOutputRejection::MixedScriptWord)
    );
    assert_eq!(
        validate_frozen_model_output("Shimokitazawa:", "Shimokitazawa:"),
        Err(ModelOutputRejection::IdenticalToSource)
    );
    assert_eq!(
        validate_frozen_model_output(
            "Ryou, can I really defeat Bocchi-chan?",
            "เรียว.... เรียวจริงๆ แล้วฆ่าบอทチ-CHAN ได้ไหม.....?"
        ),
        Err(ModelOutputRejection::ContainsSourceScript)
    );
    assert_eq!(
        crate::k4_deterministic_translation("(....................)"),
        Some("(....................)".to_string())
    );
    assert_eq!(crate::k4_deterministic_translation("Ryou:"), None);
    assert_eq!(crate::k4_deterministic_translation("Sheep:"), None);
}

#[test]
fn test_batch_translation_uses_short_aliases_for_model_payload() {
    let client_rs = fs::read_to_string("src/translator/client.rs")
        .expect("Failed to read translator client source");

    assert!(
        client_rs.contains("original_id_by_alias")
            && client_rs.contains("let alias = format!(\"u{}\", index + 1);")
            && client_rs.contains("json!({ \"id\": alias, \"text\": text })")
            && client_rs.contains("results.insert(original_id.clone(), item.translation);")
            && client_rs.contains("response_json_with_timeout")
            && client_rs.contains("tokio::time::timeout")
            && client_rs.contains("Batch translation response body timed out"),
        "Batch translation should send short model-facing ids and map responses back to real unit ids"
    );
    assert!(
        !client_rs.contains("map(|(id, text)| json!({ \"id\": id, \"text\": text }))"),
        "Batch translation must not send long unit ids directly to the local model"
    );
}

#[test]
fn test_model_page_separates_setup_target_from_loaded_runtime() {
    let html = fs::read_to_string("../src/control-center.html")
        .expect("Failed to read control-center.html");
    let js = control_center_js();

    assert!(
        html.contains(r#"data-i18n="developer.tech.loadedModel""#)
            && html.contains(r#"data-i18n="developer.tech.setupTarget""#)
            && js.contains(r#"loadedModel: "Loaded runtime model","#)
            && js.contains(r#"setupTarget: "Setup target model","#),
        "The runtime facts must distinguish the loaded runtime from the setup target"
    );
    assert!(
        html.contains(r#"<span id="model-name" class="cc-status-value">—</span>"#),
        "Loaded runtime model must not start with a static model name"
    );
    assert!(
        !html.contains(
            r#"<span id="model-name" class="cc-status-value">gemma-4-E2B-it-Q4_K_M</span>"#
        ),
        "Gemma must not be shown as the loaded runtime before backend proof"
    );
    assert!(
        !js.contains("runtimeReadinessModelName")
            && js.contains("loadedRuntimeModelName")
            && js.contains("renderLoadedRuntimeContext")
            && js.contains("get_model_runtime_status_for_model"),
        "Model page must derive loaded-runtime display and context from selected-model runtime status only"
    );
    assert!(
        !js.contains(r#"modelName.textContent = status.active_model.display_name"#)
            && !js.contains(r#"modelName.textContent = selection.display_name"#),
        "Active/setup selection must not be rendered as the loaded runtime model"
    );
}

#[test]
fn test_setup_page_keeps_long_paths_in_technical_details() {
    let html = fs::read_to_string("../src/setup.html").expect("Failed to read setup.html");
    let js = fs::read_to_string("../src/setup.js").expect("Failed to read setup.js");
    let runtime_rs =
        fs::read_to_string("src/translator/runtime.rs").expect("Failed to read runtime.rs");

    assert!(
        html.contains(r#"<dt data-i18n="aiSetup.tech.loadedModel">"#)
            && html.contains(r#"<dd id="setup-current-model">—</dd>"#)
            && html.contains(r#"id="setup-model-name""#)
            && !html.contains("setup-install-target-summary")
            && !html.contains("setup-model-file-summary")
            && !html.contains("Model folder</span>")
            && !html.contains("setup-model-path"),
        "Setup summary must show selected target separately from loaded runtime without standalone long-path fields"
    );
    let technical_start = html
        .find(r#"<details id="setup-technical-details" class="setup-technical-details hidden" data-developer-only>"#)
        .expect("Full install paths must live behind technical details shown in developer mode");
    let technical_end = technical_start
        + html[technical_start..]
            .find("</details>")
            .expect("The setup technical details must end");
    let technical = &html[technical_start..technical_end];
    assert!(
        technical.contains(r#"data-i18n="aiSetup.tech.title""#)
            && technical.contains(r#"id="setup-current-model""#)
            && technical.contains(r#"id="setup-install-target""#)
            && technical.contains(r#"id="setup-runtime-executable-path""#)
            && technical.contains(r#"id="setup-model-file-path""#),
        "Full install paths must live behind technical details"
    );
    assert!(
        !js.contains("compactSetupPath")
            && js.contains("refreshLoadedRuntimeReadout")
            && js.contains("get_model_runtime_status")
            && js.contains("loadedRuntimeNameFromStatus"),
        "Setup must keep long paths in technical details and read the loaded runtime from real runtime status"
    );
    assert!(
        js.contains("payload.status === \"completed\"")
            && js.contains("void refreshLoadedRuntimeReadout()")
            && !js.contains("el.currentModel.textContent = selectedSetupModel.display_name")
            && runtime_rs.contains("\"files_verified\""),
        "Setup must not show the selected setup target as the loaded runtime before backend runtime proof"
    );
    assert!(
        js.contains("scrollSetupToSummary"),
        "Setup completion must reset the scroll position so the ready state is visible"
    );
    assert!(
        js.contains("finish_runtime_setup")
            && js.contains("el.finish.addEventListener(\"click\", finishSetup)"),
        "Finish must use the native completion command that closes setup and refreshes Control Center"
    );
}

#[test]
fn test_setup_wiring_uses_selected_model_path_and_id() {
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");
    let setup_js = fs::read_to_string("../src/setup.js").expect("Failed to read setup.js");
    let runtime_rs =
        fs::read_to_string("src/translator/runtime.rs").expect("Failed to read runtime.rs");

    assert!(
        lib_rs.contains("get_model_path_for_id") && lib_rs.contains("&setup_model.model_id"),
        "Setup context must use the descriptor-specific model path"
    );
    assert!(
        !lib_rs.contains("setup_model.model_id != translator::runtime::DEFAULT_MODEL_ID"),
        "Setup start must not reject every non-Gemma verified model"
    );
    assert!(
        setup_js.contains("start_runtime_setup\", { modelId: selectedSetupModel.model_id }"),
        "Setup must invoke start_runtime_setup with the selected model id"
    );
    assert!(
        runtime_rs.contains("CREATE_NO_WINDOW") && runtime_rs.contains(".creation_flags("),
        "llama-server must be spawned without showing a separate console window"
    );
}

#[test]
fn test_control_center_refreshes_after_setup_and_reads_app_storage() {
    let html = fs::read_to_string("../src/control-center.html")
        .expect("Failed to read control-center.html");
    let js = control_center_js();
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");
    let cache_rs = fs::read_to_string("src/translator/cache.rs").expect("Failed to read cache.rs");

    assert!(
        html.contains("app-data-total")
            && html.contains("app-data-runtime")
            && html.contains("app-data-models")
            && html.contains("app-data-cache")
            && html.contains("app-data-sqlite-path")
            && html.contains("app-data-sqlite-status")
            && html.contains("btn-refresh-storage"),
        "Settings must expose real Kotone app data size, active SQLite connection, integrity state, and manual refresh"
    );
    assert!(
        js.contains("get_app_storage_stats")
            && js.contains("get_app_storage_diagnostics")
            && js.contains("normalizeAppStorageDiagnostics")
            && js.contains("connection_autocommit")
            && js.contains("durable_character_metadata_count")
            && js.contains("refreshAppStorageStats")
            && js.contains("runtime-setup-finished")
            && js.contains("refreshModelAndStorageStatus"),
        "Control Center must refresh runtime/model/storage data automatically after setup finishes"
    );
    assert!(
        lib_rs.contains("fn get_app_storage_stats")
            && lib_rs.contains("fn get_app_storage_diagnostics")
            && lib_rs.contains("storage_diagnostics")
            && lib_rs.contains("app_local_data_dir")
            && lib_rs.contains("directory_size_bytes")
            && lib_rs.contains("symlink_metadata")
            && lib_rs.contains("is_symlink")
            && lib_rs.contains("finish_runtime_setup"),
        "Backend storage readout must be read-only, app-local, symlink-aware, and expose setup finish"
    );
    assert!(
        cache_rs.contains("durable_row_counts")
            && cache_rs.contains("SQLITE_OPEN_READ_ONLY")
            && cache_rs.contains("connection_autocommit"),
        "Storage diagnostics must compare the live cache connection with a fresh read-only durable view"
    );
}

/// The installer's upgrade page uninstalls the old version first by default. App-local data
/// holds every translation, the AI model and the user's corrections, so only the "Delete the
/// application data" box of Tauri's own uninstaller may remove it, never a hook.
#[test]
fn test_uninstalling_or_upgrading_keeps_user_data_by_default() {
    let config: serde_json::Value = serde_json::from_str(
        &fs::read_to_string("tauri.conf.json").expect("Failed to read tauri.conf.json"),
    )
    .expect("tauri.conf.json is valid JSON");
    let nsis = &config["bundle"]["windows"]["nsis"];
    assert!(nsis.is_object(), "the Windows installer is NSIS");
    if let Some(hooks_path) = nsis["installerHooks"].as_str() {
        let hooks = fs::read_to_string(hooks_path).expect("Failed to read the installer hooks");
        assert!(
            !hooks.contains("LOCALAPPDATA") && !hooks.contains("RMDir"),
            "installer hooks run on upgrades too and must not delete user data"
        );
    }
}

#[test]
fn test_directory_size_bytes_counts_files_read_only() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock before unix epoch")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("kotone-storage-size-{unique}"));
    let nested = root.join("nested");

    fs::create_dir_all(&nested).expect("create temp storage fixture");
    fs::write(root.join("runtime.bin"), [1_u8, 2, 3, 4, 5]).expect("write runtime fixture");
    fs::write(nested.join("model.bin"), [6_u8, 7, 8]).expect("write model fixture");

    let (bytes, skipped) = crate::directory_size_bytes(&root);
    fs::remove_dir_all(&root).expect("remove temp storage fixture");

    assert_eq!(bytes, 8);
    assert_eq!(skipped, 0);
}

#[test]
fn test_k4_generation_registers_before_the_local_ai_starts_and_saved_work_is_read() {
    let lib_rs = fs::read_to_string("src/lib.rs").expect("Failed to read lib.rs");
    let command = lib_rs
        .split("async fn generate_k4_static_patch_artifact(")
        .nth(1)
        .expect("K4 generation command is present");
    let position = |needle: &str| {
        command
            .find(needle)
            .unwrap_or_else(|| panic!("{needle} is missing from the K4 generation command"))
    };
    let registered = position("register_k4_generation(");
    let game_checked = position("k4_project_not_ready_error(");
    let saved_work_read = position("prepare_k4_job(");
    let ai_started = position("start_local_ai_for_k4_run(");

    assert!(
        registered < position("list_profile_manual_corrections(") && registered < saved_work_read,
        "The run must be registered before saved corrections and results are read, so Pause, Quit, the close button, the AI source lock and keep-awake cover the whole run and a correction saved meanwhile is refused"
    );
    assert!(
        game_checked < ai_started && saved_work_read < ai_started,
        "A game that cannot be translated, or whose lines are all saved, must not start the local AI"
    );
}
