//! Read-only extraction of the lines to translate from Ren'Py scripts, RPG Maker MV/MZ data
//! files and TyranoScript scenarios.

use crate::source_capability::{
    self, is_rpg_maker_data_source_path, is_tyrano_script_scenario_source_path,
    TranslationReadinessState,
};
use crate::token_validation;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

const PROJECT_DRAFT_KIND: &str = "static_translation_project_draft";
const MAX_TRANSLATION_UNIT_TEXT_BYTES: usize = 8 * 1024;
const MAX_SPEAKER_NAME_BYTES: usize = 80;
/// Increment when the readers in this module, or the placeholder rules in token_validation,
/// change what an unchanged game yields. The next run then plans a new job, which takes over
/// the lines the game's earlier jobs already translated.
pub(crate) const TRANSLATION_UNIT_RULES_VERSION: u32 = 2;
/// Where RPG Maker MZ keeps the name box text of Show Text (code 101); MV has no such parameter.
pub(crate) const RPG_MAKER_SPEAKER_NAME_PARAMETER: usize = 4;
/// Message codes that open a name box in common RPG Maker MV message plugins: `\n<Name>`.
const RPG_MAKER_NAME_BOX_CODES: [&str; 3] = ["\\n<", "\\nc<", "\\nr<"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationProjectDraftState {
    ExtractedReadOnly,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationUnitKind {
    Narration,
    SpeakerDialogue,
    MenuChoice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationProjectDraft {
    pub draft_kind: String,
    pub draft_id: String,
    pub profile_id: String,
    pub display_name: String,
    pub installation_path: String,
    pub readiness_state: TranslationReadinessState,
    pub draft_state: TranslationProjectDraftState,
    pub extraction_allowed: bool,
    pub project_creation_allowed: bool,
    pub patch_build_allowed: bool,
    pub patch_apply_allowed: bool,
    pub blockers: Vec<TranslationProjectBlocker>,
    pub units: Vec<TranslationUnitDraft>,
    pub warnings: Vec<TranslationProjectWarning>,
    pub source_documents: Vec<ProjectSourceDocument>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationProjectBlocker {
    pub code: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TranslationProjectWarning {
    pub relative_path: String,
    pub line_number: Option<usize>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectSourceDocument {
    pub relative_path: String,
    pub fingerprint_sha256: String,
    pub byte_len: u64,
    pub extracted_unit_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationUnitDraft {
    pub unit_id: String,
    pub kind: TranslationUnitKind,
    pub source_file: String,
    pub line_number: usize,
    pub original_text: String,
    pub speaker: Option<String>,
    pub source_fingerprint_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationProjectError {
    pub code: &'static str,
    pub message: String,
}

impl TranslationProjectError {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn to_client_message(&self) -> String {
        format!("{} [{}]", self.message, self.code)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExtractionContext {
    menu_indent: Option<usize>,
    skip_block_indent: Option<usize>,
}

impl ExtractionContext {
    fn new() -> Self {
        Self {
            menu_indent: None,
            skip_block_indent: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedUnit {
    kind: TranslationUnitKind,
    text: String,
    speaker: Option<String>,
}

pub fn draft_translation_project(
    report: &source_capability::TranslationReadinessReport,
) -> Result<TranslationProjectDraft, TranslationProjectError> {
    let blockers = extraction_blockers(report);
    if !blockers.is_empty() {
        return Ok(blocked_draft(report, blockers));
    }

    let installation_root = canonical_installation_root(&report.installation_path)?;
    let mut units = Vec::new();
    let mut warnings = Vec::new();
    let mut source_documents = Vec::new();

    for document in &report.translatable_documents {
        let document_path = match safe_document_path(&installation_root, &document.relative_path) {
            Ok(path) => path,
            Err(reason) => {
                warnings.push(TranslationProjectWarning {
                    relative_path: document.relative_path.clone(),
                    line_number: None,
                    reason,
                });
                continue;
            }
        };

        let content = match fs::read_to_string(&document_path) {
            Ok(content) => content,
            Err(err) => {
                warnings.push(TranslationProjectWarning {
                    relative_path: document.relative_path.clone(),
                    line_number: None,
                    reason: format!(
                        "Source document could not be read as UTF-8: {}",
                        io_kind(&err)
                    ),
                });
                continue;
            }
        };

        let before_count = units.len();
        extract_document_units(report, document, &content, &mut units, &mut warnings);
        source_documents.push(ProjectSourceDocument {
            relative_path: document.relative_path.clone(),
            fingerprint_sha256: document.fingerprint_sha256.clone(),
            byte_len: document.byte_len,
            extracted_unit_count: units.len().saturating_sub(before_count),
        });
    }

    let blockers = project_blockers(report, units.len());
    let project_ready =
        blockers.is_empty() && report.readiness_state == TranslationReadinessState::ReadyForProject;

    Ok(TranslationProjectDraft {
        draft_kind: PROJECT_DRAFT_KIND.to_string(),
        draft_id: draft_id(report),
        profile_id: report.game_identity.profile_id.clone(),
        display_name: report.game_identity.display_name.clone(),
        installation_path: report.installation_path.clone(),
        readiness_state: report.readiness_state,
        draft_state: TranslationProjectDraftState::ExtractedReadOnly,
        extraction_allowed: true,
        project_creation_allowed: project_ready,
        patch_build_allowed: project_ready,
        patch_apply_allowed: project_ready,
        blockers,
        units,
        warnings,
        source_documents,
    })
}

fn blocked_draft(
    report: &source_capability::TranslationReadinessReport,
    blockers: Vec<TranslationProjectBlocker>,
) -> TranslationProjectDraft {
    TranslationProjectDraft {
        draft_kind: PROJECT_DRAFT_KIND.to_string(),
        draft_id: draft_id(report),
        profile_id: report.game_identity.profile_id.clone(),
        display_name: report.game_identity.display_name.clone(),
        installation_path: report.installation_path.clone(),
        readiness_state: report.readiness_state,
        draft_state: TranslationProjectDraftState::Blocked,
        extraction_allowed: false,
        project_creation_allowed: false,
        patch_build_allowed: false,
        patch_apply_allowed: false,
        blockers,
        units: Vec::new(),
        warnings: Vec::new(),
        source_documents: Vec::new(),
    }
}

fn extraction_blockers(
    report: &source_capability::TranslationReadinessReport,
) -> Vec<TranslationProjectBlocker> {
    match report.readiness_state {
        TranslationReadinessState::ReadyForProject | TranslationReadinessState::NeedsFontPlan => {
            Vec::new()
        }
        TranslationReadinessState::NeedsManualReview => vec![TranslationProjectBlocker {
            code: "manual_review_required".to_string(),
            reason: "Readiness report requires manual review before extracting translation units."
                .to_string(),
        }],
        TranslationReadinessState::NeedsModel => vec![TranslationProjectBlocker {
            code: "model_required_before_project".to_string(),
            reason: "Readiness report requires model readiness before this project path proceeds."
                .to_string(),
        }],
        TranslationReadinessState::NeedsWritePermission => vec![TranslationProjectBlocker {
            code: "write_permission_unresolved".to_string(),
            reason: "Readiness report requires write-permission review before this project path proceeds."
                .to_string(),
        }],
        TranslationReadinessState::OverlayFallbackRecommended => vec![TranslationProjectBlocker {
            code: "overlay_fallback_recommended".to_string(),
            reason: "No accessible source documents are approved for static extraction.".to_string(),
        }],
        TranslationReadinessState::BlockedUnsupportedEngine => vec![TranslationProjectBlocker {
            code: "unsupported_engine".to_string(),
            reason: "Detected engine does not have a Slice 4 translation unit extractor.".to_string(),
        }],
        TranslationReadinessState::BlockedProtectedArchive => vec![TranslationProjectBlocker {
            code: "protected_archive".to_string(),
            reason: "Archive-only or protected source is not extracted by Slice 4.".to_string(),
        }],
        TranslationReadinessState::BlockedUnsafeGame => vec![TranslationProjectBlocker {
            code: "unsafe_game".to_string(),
            reason: "Profile safety classification blocks static translation extraction."
                .to_string(),
        }],
    }
}

fn project_blockers(
    report: &source_capability::TranslationReadinessReport,
    unit_count: usize,
) -> Vec<TranslationProjectBlocker> {
    let mut blockers = Vec::new();
    if report.readiness_state == TranslationReadinessState::NeedsFontPlan {
        blockers.push(TranslationProjectBlocker {
            code: "font_style_plan_required".to_string(),
            reason: "Thai font/style plan is unresolved; project creation, patch build, and patch apply remain blocked."
                .to_string(),
        });
    }
    if report.readiness_state == TranslationReadinessState::ReadyForProject && unit_count == 0 {
        blockers.push(TranslationProjectBlocker {
            code: "translation_units_not_found".to_string(),
            reason: "No bounded static translation units were found in supported source documents."
                .to_string(),
        });
    }
    blockers
}

/// One line to translate as an engine reader found it, before it gets its unit ID.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedLine {
    line_number: usize,
    unit: ParsedUnit,
}

#[derive(Debug, Default)]
struct ParsedDocument {
    lines: Vec<ParsedLine>,
    /// Line number, when known, and reason of every part that was not read.
    skipped: Vec<(Option<usize>, String)>,
}

fn parse_document(relative_path: &str, content: &str) -> ParsedDocument {
    if is_rpg_maker_data_source_path(relative_path) {
        parse_rpg_maker_document(content)
    } else if is_tyrano_script_scenario_source_path(relative_path) {
        parse_tyrano_script_document(content)
    } else {
        parse_renpy_document(content)
    }
}

/// True when the document holds at least one line a translation would cover.
pub(crate) fn document_has_translatable_line(relative_path: &str, content: &str) -> bool {
    !parse_document(relative_path, content).lines.is_empty()
}

/// Line numbers of a TyranoScript scenario that hold text, so the patch writer never writes
/// over a line that is code.
pub(crate) fn tyrano_script_text_lines(content: &str) -> BTreeSet<usize> {
    parse_tyrano_script_document(content)
        .lines
        .iter()
        .map(|line| line.line_number)
        .collect()
}

fn extract_document_units(
    report: &source_capability::TranslationReadinessReport,
    document: &source_capability::SourceDocumentReport,
    content: &str,
    units: &mut Vec<TranslationUnitDraft>,
    warnings: &mut Vec<TranslationProjectWarning>,
) {
    let parsed = parse_document(&document.relative_path, content);
    units.extend(
        parsed
            .lines
            .into_iter()
            .map(|ParsedLine { line_number, unit }| TranslationUnitDraft {
                unit_id: unit_id(report, document, line_number, &unit),
                kind: unit.kind,
                source_file: document.relative_path.clone(),
                line_number,
                original_text: unit.text,
                speaker: unit.speaker,
                source_fingerprint_sha256: document.fingerprint_sha256.clone(),
            }),
    );
    warnings.extend(parsed.skipped.into_iter().map(|(line_number, reason)| {
        TranslationProjectWarning {
            relative_path: document.relative_path.clone(),
            line_number,
            reason,
        }
    }));
}

fn parse_renpy_document(content: &str) -> ParsedDocument {
    let mut document = ParsedDocument::default();
    let mut context = ExtractionContext::new();
    for (index, line) in content.lines().enumerate() {
        let line_number = index + 1;
        if let Some(unit) = parse_renpy_line(line, &mut context) {
            document.lines.push(ParsedLine { line_number, unit });
        } else if should_warn_for_skipped_line(line) {
            document.skipped.push((
                Some(line_number),
                "Skipped unsupported or ambiguous Ren'Py string syntax.".to_string(),
            ));
        }
    }
    document
}

fn parse_rpg_maker_document(content: &str) -> ParsedDocument {
    let value: Value = match serde_json::from_str(strip_utf8_bom(content)) {
        Ok(value) => value,
        Err(err) => {
            return ParsedDocument {
                lines: Vec::new(),
                skipped: vec![(
                    None,
                    format!("Skipped invalid RPG Maker JSON source: {err}"),
                )],
            }
        }
    };
    let mut reader = RpgMakerReader::default();
    reader.visit(&value);
    ParsedDocument {
        lines: reader.lines,
        skipped: Vec::new(),
    }
}

fn parse_tyrano_script_document(content: &str) -> ParsedDocument {
    let mut reader = TyranoScriptReader::default();
    let lines = strip_utf8_bom(content)
        .lines()
        .enumerate()
        .filter_map(|(index, line)| {
            reader.read_line(line).map(|unit| ParsedLine {
                line_number: index + 1,
                unit,
            })
        })
        .collect();
    ParsedDocument {
        lines,
        skipped: Vec::new(),
    }
}

fn strip_utf8_bom(content: &str) -> &str {
    content.strip_prefix('\u{feff}').unwrap_or(content)
}

/// Reads the event commands of one RPG Maker data file in order.
#[derive(Debug, Default)]
struct RpgMakerReader {
    /// Texts seen so far. The patch writer (translation_job.rs) counts the same texts in the
    /// same order, so a line's number finds its text again.
    sequence: usize,
    /// Who says the message being read, when the game names them.
    speaker: Option<String>,
    /// True after a text line of the message; only its first line can be a name label.
    in_message: bool,
    lines: Vec<ParsedLine>,
}

impl RpgMakerReader {
    fn visit(&mut self, value: &Value) {
        match value {
            Value::Array(values) => {
                for item in values {
                    self.visit(item);
                }
            }
            Value::Object(map) => {
                self.read_command(map);
                for item in map.values() {
                    self.visit(item);
                }
            }
            _ => {}
        }
    }

    fn read_command(&mut self, command: &serde_json::Map<String, Value>) {
        let Some(code) = command.get("code").and_then(Value::as_i64) else {
            return;
        };
        let parameters = command
            .get("parameters")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let first_text = parameters.first().and_then(Value::as_str);
        match code {
            401 => {
                if let Some(text) = first_text {
                    self.read_message_line(text);
                }
                self.in_message = true;
                return;
            }
            101 => {
                let name = parameters
                    .get(RPG_MAKER_SPEAKER_NAME_PARAMETER)
                    .and_then(Value::as_str);
                if let Some(name) = name {
                    self.push(name, TranslationUnitKind::Narration, None);
                }
                self.speaker = name.and_then(rpg_maker_speaker_name);
            }
            405 => {
                if let Some(text) = first_text {
                    self.push(text, TranslationUnitKind::Narration, None);
                }
                self.speaker = None;
            }
            102 => {
                let choices = parameters.first().and_then(Value::as_array);
                for choice in choices.into_iter().flatten().filter_map(Value::as_str) {
                    self.push(choice, TranslationUnitKind::MenuChoice, None);
                }
                self.speaker = None;
            }
            _ => self.speaker = None,
        }
        self.in_message = false;
    }

    fn read_message_line(&mut self, text: &str) {
        if !self.in_message {
            if let Some(name) = speaker_label_name(&token_validation::without_rpg_maker_codes(text))
            {
                self.speaker = Some(name);
                self.push(text, TranslationUnitKind::Narration, None);
                return;
            }
        }
        if let Some(name) = rpg_maker_name_box(text) {
            self.speaker = Some(name);
        }
        let kind = if self.speaker.is_some() {
            TranslationUnitKind::SpeakerDialogue
        } else {
            TranslationUnitKind::Narration
        };
        self.push(text, kind, self.speaker.clone());
    }

    fn push(&mut self, text: &str, kind: TranslationUnitKind, speaker: Option<String>) {
        let normalized = text.trim();
        if normalized.is_empty() || normalized.len() > MAX_TRANSLATION_UNIT_TEXT_BYTES {
            return;
        }
        self.sequence += 1;
        self.lines.push(ParsedLine {
            line_number: self.sequence,
            unit: ParsedUnit {
                kind,
                text: normalized.to_string(),
                speaker,
            },
        });
    }
}

fn rpg_maker_speaker_name(text: &str) -> Option<String> {
    let plain = token_validation::without_rpg_maker_codes(text);
    let name = plain.trim();
    (!name.is_empty() && name.len() <= MAX_SPEAKER_NAME_BYTES).then(|| name.to_string())
}

/// The name in a name box code that starts a message line, such as `\n<Angel>Hello`.
fn rpg_maker_name_box(text: &str) -> Option<String> {
    let text = text.trim_start();
    let lower = text.to_ascii_lowercase();
    let code = RPG_MAKER_NAME_BOX_CODES
        .iter()
        .find(|code| lower.starts_with(**code))?;
    let (name, _) = text[code.len()..].split_once('>')?;
    rpg_maker_speaker_name(name)
}

/// The character's name when a whole message line is only a name label: `Angel:`,
/// `"Voice":`, `ミナ：` or `【ミナ】`.
fn speaker_label_name(text: &str) -> Option<String> {
    let text = text.trim();
    let name = text
        .strip_suffix([':', '：'])
        .or_else(|| {
            text.strip_prefix('【')
                .and_then(|rest| rest.strip_suffix('】'))
        })?
        .trim();
    let is_name_char = |ch: char| {
        ch.is_alphanumeric()
            || matches!(
                ch,
                ' ' | '　' | '.' | '_' | '-' | '\'' | '"' | '(' | ')' | '[' | ']' | '&' | '・'
            )
    };
    (name.len() <= MAX_SPEAKER_NAME_BYTES
        && name.chars().any(char::is_alphabetic)
        && name.chars().all(is_name_char))
    .then(|| name.to_string())
}

fn parse_renpy_line(line: &str, context: &mut ExtractionContext) -> Option<ParsedUnit> {
    let indent = leading_indent(line);
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }

    if let Some(block_indent) = context.skip_block_indent {
        if indent > block_indent {
            return None;
        }
        context.skip_block_indent = None;
    }

    if starts_skip_block(trimmed) {
        context.skip_block_indent = Some(indent);
        context.menu_indent = None;
        return None;
    }

    if trimmed == "menu:" {
        context.menu_indent = Some(indent);
        return None;
    }

    if let Some(menu_indent) = context.menu_indent {
        if indent <= menu_indent {
            context.menu_indent = None;
        } else if let Some(choice) = parse_menu_choice(trimmed) {
            return Some(choice);
        } else {
            return None;
        }
    }

    parse_narration(trimmed).or_else(|| parse_speaker_dialogue(trimmed))
}

fn parse_narration(trimmed: &str) -> Option<ParsedUnit> {
    let literal = parse_only_quoted_literal(trimmed)?;
    safe_simple_text(&literal).then(|| ParsedUnit {
        kind: TranslationUnitKind::Narration,
        text: literal,
        speaker: None,
    })
}

fn parse_speaker_dialogue(trimmed: &str) -> Option<ParsedUnit> {
    let (speaker, rest) = split_first_token(trimmed)?;
    if !is_simple_identifier(speaker) || is_reserved_statement(speaker) {
        return None;
    }
    let literal = parse_only_quoted_literal(rest)?;
    safe_simple_text(&literal).then(|| ParsedUnit {
        kind: TranslationUnitKind::SpeakerDialogue,
        text: literal,
        speaker: Some(speaker.to_string()),
    })
}

fn parse_menu_choice(trimmed: &str) -> Option<ParsedUnit> {
    let (literal, end_index, had_escape) = parse_quoted_literal(trimmed, 0)?;
    if had_escape || !safe_simple_text(&literal) {
        return None;
    }
    let tail = trimmed[end_index..].trim();
    (tail == ":").then(|| ParsedUnit {
        kind: TranslationUnitKind::MenuChoice,
        text: literal,
        speaker: None,
    })
}

/// Parts of a TyranoScript scenario that are not its text, although their lines look like it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TyranoScriptBlock {
    /// JavaScript between `[iscript]` and `[endscript]`.
    Script,
    /// Markup between `[html]` and `[endhtml]`.
    Html,
    /// `/*` to `*/`.
    Comment,
}

impl TyranoScriptBlock {
    /// The block `line` opens, and the rest of the line after the opening.
    fn opened_by(line: &str) -> Option<(Self, &str)> {
        if let Some(rest) = line.strip_prefix("/*") {
            return Some((Self::Comment, rest));
        }
        [(Self::Script, "iscript"), (Self::Html, "html")]
            .into_iter()
            .find_map(|(block, tag)| tyrano_tag_start(line, tag).map(|rest| (block, rest)))
    }

    fn ends_in(self, line: &str) -> bool {
        match self {
            Self::Script => tyrano_tag_start(line, "endscript").is_some(),
            Self::Html => tyrano_tag_start(line, "endhtml").is_some(),
            Self::Comment => line.contains("*/"),
        }
    }
}

/// The text after tag `name` when `line` holds it as `[name ...]` or is the command `@name ...`.
fn tyrano_tag_start<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let after_name = |rest: &'a str| {
        rest.strip_prefix(name).filter(|rest| {
            rest.chars()
                .next()
                .is_none_or(|ch| ch == ']' || ch.is_whitespace())
        })
    };
    line.strip_prefix('@').and_then(after_name).or_else(|| {
        line.match_indices('[')
            .find_map(|(index, _)| after_name(line[index + 1..].trim_start()))
    })
}

#[derive(Debug, Default)]
struct TyranoScriptReader {
    speaker: Option<String>,
    block: Option<TyranoScriptBlock>,
}

impl TyranoScriptReader {
    fn read_line(&mut self, line: &str) -> Option<ParsedUnit> {
        let trimmed = line.trim();
        if let Some(block) = self.block {
            if block.ends_in(trimmed) {
                self.block = None;
            }
            return None;
        }
        if trimmed.is_empty()
            || trimmed.starts_with(';')
            || trimmed.starts_with("//")
            || trimmed.starts_with('*')
        {
            return None;
        }
        if let Some((block, rest)) = TyranoScriptBlock::opened_by(trimmed) {
            if !block.ends_in(rest) {
                self.block = Some(block);
            }
            return None;
        }
        // `#name` or `#name:face` names who speaks next, and `#` alone returns to narration.
        if let Some(label) = trimmed.strip_prefix('#') {
            self.speaker = tyrano_speaker_name(label);
            return None;
        }
        if trimmed.len() > MAX_TRANSLATION_UNIT_TEXT_BYTES {
            return None;
        }
        if let Some(kind) = tyrano_text_attribute_kind(trimmed) {
            return Some(ParsedUnit {
                kind,
                text: trimmed.to_string(),
                speaker: None,
            });
        }
        if trimmed.starts_with('@') || token_validation::tyrano_line_is_only_tags(trimmed) {
            return None;
        }
        let speaker = self.speaker.clone();
        Some(ParsedUnit {
            kind: if speaker.is_some() {
                TranslationUnitKind::SpeakerDialogue
            } else {
                TranslationUnitKind::Narration
            },
            text: trimmed.to_string(),
            speaker,
        })
    }
}

/// A name the game sets while it runs (`&f.name`, `[emb ...]`) is not known here.
fn tyrano_speaker_name(label: &str) -> Option<String> {
    let name = label.split(':').next().unwrap_or_default().trim();
    (!name.is_empty()
        && name.len() <= MAX_SPEAKER_NAME_BYTES
        && !name.starts_with('&')
        && !name.contains(['[', ']']))
    .then(|| name.to_string())
}

/// The kind of a line that is one command showing its `text` attribute to the player, such as
/// the choice button `[glink text="Yes" target="*yes"]`.
fn tyrano_text_attribute_kind(trimmed: &str) -> Option<TranslationUnitKind> {
    let tag = token_validation::tyrano_text_attribute(trimmed, 0)?;
    if tag.tag_end != trimmed.len() || tag.value(trimmed).trim().is_empty() {
        return None;
    }
    Some(if tag.is_choice {
        TranslationUnitKind::MenuChoice
    } else {
        TranslationUnitKind::Narration
    })
}

fn parse_only_quoted_literal(input: &str) -> Option<String> {
    let (literal, end_index, had_escape) = parse_quoted_literal(input, 0)?;
    let tail = input[end_index..].trim();
    (!had_escape && tail.is_empty()).then_some(literal)
}

fn parse_quoted_literal(input: &str, start_index: usize) -> Option<(String, usize, bool)> {
    if input.as_bytes().get(start_index).copied() != Some(b'"') {
        return None;
    }

    let mut value = String::new();
    let mut escaped = false;
    let mut had_escape = false;
    for (relative_index, ch) in input[start_index + 1..].char_indices() {
        let absolute_index = start_index + 1 + relative_index;
        if escaped {
            had_escape = true;
            value.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => return Some((value, absolute_index + ch.len_utf8(), had_escape)),
            _ => value.push(ch),
        }
    }
    None
}

fn safe_simple_text(text: &str) -> bool {
    let trimmed = text.trim();
    !trimmed.is_empty()
        && text.len() <= MAX_TRANSLATION_UNIT_TEXT_BYTES
        && !contains_interpolation_or_tag(text)
        && !looks_like_file_path(text)
}

fn contains_interpolation_or_tag(text: &str) -> bool {
    text.contains('[')
        || text.contains(']')
        || text.contains('{')
        || text.contains('}')
        || text.contains("%(")
}

fn looks_like_file_path(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains('/')
        || lower.contains('\\')
        || [
            ".png", ".jpg", ".jpeg", ".webp", ".ogg", ".mp3", ".wav", ".rpy", ".rpa",
        ]
        .iter()
        .any(|extension| lower.ends_with(extension))
}

fn split_first_token(input: &str) -> Option<(&str, &str)> {
    let split_index = input.find(char::is_whitespace)?;
    let token = &input[..split_index];
    let rest = input[split_index..].trim_start();
    Some((token, rest))
}

fn is_simple_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '_' || first.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

fn is_reserved_statement(token: &str) -> bool {
    matches!(
        token,
        "call"
            | "default"
            | "define"
            | "elif"
            | "else"
            | "for"
            | "hide"
            | "if"
            | "image"
            | "init"
            | "jump"
            | "label"
            | "menu"
            | "pass"
            | "pause"
            | "play"
            | "python"
            | "queue"
            | "return"
            | "scene"
            | "screen"
            | "show"
            | "stop"
            | "style"
            | "transform"
            | "translate"
            | "while"
            | "with"
    )
}

fn starts_skip_block(trimmed: &str) -> bool {
    trimmed == "python:"
        || trimmed.starts_with("python ")
        || trimmed.starts_with("init python:")
        || trimmed.starts_with("screen ")
        || trimmed.starts_with("transform ")
        || trimmed.starts_with("translate ")
}

fn should_warn_for_skipped_line(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('#')
        || trimmed.starts_with("label ")
        || trimmed == "menu:"
    {
        return false;
    }
    trimmed.contains('"')
}

fn leading_indent(line: &str) -> usize {
    line.chars()
        .take_while(|ch| *ch == ' ' || *ch == '\t')
        .map(|ch| if ch == '\t' { 4 } else { 1 })
        .sum()
}

fn canonical_installation_root(path: &str) -> Result<PathBuf, TranslationProjectError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(TranslationProjectError::new(
            "PROJECT_DRAFT_PATH_EMPTY",
            "Readiness report installation path is empty",
        ));
    }
    let canonical = PathBuf::from(trimmed).canonicalize().map_err(|err| {
        TranslationProjectError::new(
            "PROJECT_DRAFT_PATH_UNREADABLE",
            format!(
                "Readiness report installation path cannot be read: {}",
                io_kind(&err)
            ),
        )
    })?;
    if !canonical.is_dir() {
        return Err(TranslationProjectError::new(
            "PROJECT_DRAFT_PATH_NOT_DIRECTORY",
            "Readiness report installation path is not a directory",
        ));
    }
    Ok(canonical)
}

fn safe_document_path(root: &Path, relative_path: &str) -> Result<PathBuf, String> {
    let relative = Path::new(relative_path);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::Prefix(_)))
    {
        return Err("Readiness report document path is not a safe relative path.".to_string());
    }
    let candidate = root.join(relative);
    let canonical = candidate
        .canonicalize()
        .map_err(|err| format!("Source document path cannot be read: {}", io_kind(&err)))?;
    if !canonical.starts_with(root) {
        return Err("Readiness report document path escapes the installation root.".to_string());
    }
    Ok(canonical)
}

/// Like the unit IDs, it does not depend on the game's saved folder or analysis: moving the
/// game or checking it again must not orphan its translated lines.
fn draft_id(report: &source_capability::TranslationReadinessReport) -> String {
    hash_to_id("draft", &[&report.game_identity.profile_id])
}

fn unit_id(
    report: &source_capability::TranslationReadinessReport,
    document: &source_capability::SourceDocumentReport,
    line_number: usize,
    parsed: &ParsedUnit,
) -> String {
    hash_to_id(
        "unit",
        &[
            &report.game_identity.profile_id,
            &document.relative_path,
            &document.fingerprint_sha256,
            &line_number.to_string(),
            unit_kind_id(parsed.kind),
            parsed.speaker.as_deref().unwrap_or(""),
            &parsed.text,
        ],
    )
}

fn hash_to_id(prefix: &str, parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    let digest = hasher.finalize();
    let hex = digest
        .iter()
        .map(|byte| format!("{:02x}", byte))
        .collect::<String>();
    format!("{prefix}_{hex}")
}

fn unit_kind_id(kind: TranslationUnitKind) -> &'static str {
    match kind {
        TranslationUnitKind::Narration => "narration",
        TranslationUnitKind::SpeakerDialogue => "speaker_dialogue",
        TranslationUnitKind::MenuChoice => "menu_choice",
    }
}

fn io_kind(err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::NotFound => "not found",
        io::ErrorKind::PermissionDenied => "permission denied",
        io::ErrorKind::InvalidInput => "invalid input",
        io::ErrorKind::InvalidData => "invalid data",
        io::ErrorKind::TimedOut => "timed out",
        io::ErrorKind::Interrupted => "interrupted",
        _ => "I/O error",
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::{GameProfile, InstallationStatus, PreferredDeliveryMode};
    use crate::source_capability;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_root(name: &str) -> PathBuf {
        let id = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "kotone_translation_project_{}_{}_{}",
            std::process::id(),
            id,
            name
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("create temp root");
        root
    }

    fn write_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, content).expect("write fixture");
    }

    fn profile(root: &Path, engine: &str, safety: &str) -> GameProfile {
        GameProfile {
            profile_id: "gp_project_test".to_string(),
            display_name: "Project Fixture VN".to_string(),
            canonical_installation_path: root.to_string_lossy().to_string(),
            canonical_executable_path: None,
            executable_filename: None,
            engine: engine.to_string(),
            engine_confidence: "high".to_string(),
            safety_classification: safety.to_string(),
            capability_static_patch: "candidate".to_string(),
            capability_game_bridge: "manual_review".to_string(),
            capability_overlay: "available".to_string(),
            executable_architecture: None,
            executable_file_size: None,
            executable_last_modified_unix_secs: None,
            executable_sha256: None,
            analysis_id: "analysis-project-test".to_string(),
            analysis_fingerprint: "analysis-project-fingerprint".to_string(),
            preferred_delivery_mode: PreferredDeliveryMode::Auto,
            source_language_override: None,
            installation_status: InstallationStatus::Available,
            user_notes: None,
            created_at: "2026-06-22T00:00:00Z".to_string(),
            updated_at: "2026-06-22T00:00:00Z".to_string(),
            last_seen_at: None,
            revision: 1,
            warnings: Vec::new(),
        }
    }

    fn scan(
        root: &Path,
        engine: &str,
        safety: &str,
    ) -> source_capability::TranslationReadinessReport {
        source_capability::scan_source_capability(&profile(root, engine, safety))
            .expect("scan source capability")
    }

    fn draft(root: &Path) -> TranslationProjectDraft {
        let report = scan(root, "renpy", "safe_offline");
        draft_translation_project(&report).expect("draft translation project")
    }

    #[test]
    fn plain_renpy_dialogue_and_narration_produce_stable_units() {
        let root = temp_root("plain_units");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"Narration line.\"\n    e \"Speaker line.\"\n",
        );

        let first = draft(&root);
        let second = draft(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(first.units.len(), 2);
        assert_eq!(first.units, second.units);
        assert!(first
            .units
            .iter()
            .all(|unit| unit.source_file == "game/script.rpy"));
    }

    #[test]
    fn speaker_dialogue_and_narration_keep_distinct_metadata() {
        let root = temp_root("metadata");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"Narration line.\"\n    e \"Speaker line.\"\n",
        );

        let draft = draft(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(draft.units[0].kind, TranslationUnitKind::Narration);
        assert_eq!(draft.units[0].speaker, None);
        assert_eq!(draft.units[1].kind, TranslationUnitKind::SpeakerDialogue);
        assert_eq!(draft.units[1].speaker.as_deref(), Some("e"));
    }

    #[test]
    fn comments_labels_assignments_python_blocks_and_file_paths_are_not_units() {
        let root = temp_root("excluded");
        write_file(
            &root.join("game/script.rpy"),
            "# \"Comment text\"\nlabel start:\ndefine e = Character(\"Eileen\")\ndefault score = 0\npython:\n    config.name = \"Fixture\"\nimage bg = \"images/bg.png\"\nplay music \"audio/theme.ogg\"\n    \"Safe narration.\"\n",
        );

        let draft = draft(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(draft.units.len(), 1);
        assert_eq!(draft.units[0].original_text, "Safe narration.");
        assert!(draft.warnings.len() >= 3);
    }

    #[test]
    fn menu_choices_are_extracted_only_from_simple_menu_entries() {
        let root = temp_root("menu");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    menu:\n        \"Go left\":\n            jump left\n        \"Use {color=#fff}tag{/color}\":\n            jump tagged\n",
        );

        let draft = draft(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(draft.units.len(), 1);
        assert_eq!(draft.units[0].kind, TranslationUnitKind::MenuChoice);
        assert_eq!(draft.units[0].original_text, "Go left");
    }

    #[test]
    fn translation_tree_sources_are_not_extracted_from_report_documents() {
        let root = temp_root("translation_tree");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"Source\"\n",
        );
        write_file(
            &root.join("game/tl/ja/script.rpy"),
            "translate ja start:\n    \"Do not extract\"\n",
        );

        let draft = draft(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(draft.units.len(), 1);
        assert_eq!(draft.units[0].original_text, "Source");
        assert!(draft
            .units
            .iter()
            .all(|unit| !unit.source_file.starts_with("game/tl/")));
    }

    #[test]
    fn target_translation_tree_manual_review_blocks_extraction() {
        let root = temp_root("target_translation_tree");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"Source\"\n",
        );
        write_file(
            &root.join("game/tl/th/script.rpy"),
            "translate th start:\n    \"Existing target\"\n",
        );
        let report = scan(&root, "renpy", "safe_offline");

        let draft = draft_translation_project(&report).expect("draft translation project");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(draft.draft_state, TranslationProjectDraftState::Blocked);
        assert!(draft.units.is_empty());
        assert!(draft
            .blockers
            .iter()
            .any(|blocker| blocker.code == "manual_review_required"));
    }

    #[test]
    fn needs_font_plan_allows_extraction_but_blocks_project_build_and_apply() {
        let root = temp_root("needs_font");
        write_file(
            &root.join("game/script.rpy"),
            "label start:\n    \"Source\"\n",
        );

        let draft = draft(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            draft.readiness_state,
            TranslationReadinessState::NeedsFontPlan
        );
        assert!(draft.extraction_allowed);
        assert!(!draft.project_creation_allowed);
        assert!(!draft.patch_build_allowed);
        assert!(!draft.patch_apply_allowed);
        assert!(draft
            .blockers
            .iter()
            .any(|blocker| blocker.code == "font_style_plan_required"));
    }

    #[test]
    fn rpg_maker_json_commands_produce_ready_project_units() {
        let root = temp_root("rpg_json_units");
        write_file(
            &root.join("www/data/Map002.json"),
            r#"{
              "events": [
                null,
                {
                  "pages": [
                    {
                      "list": [
                        {"code":401,"parameters":["Angel: "]},
                        {"code":401,"parameters":["You finally came over!"]},
                        {"code":102,"parameters":[["Ask about the bell","Leave"],0,0,2,0]}
                      ]
                    }
                  ]
                }
              ]
            }"#,
        );
        let report = scan(&root, "RPG Maker", "safe_offline");

        let draft = draft_translation_project(&report).expect("draft translation project");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(
            draft.readiness_state,
            TranslationReadinessState::ReadyForProject
        );
        assert!(draft.project_creation_allowed);
        assert!(draft.patch_build_allowed);
        assert!(draft.patch_apply_allowed);
        assert!(draft.blockers.is_empty());
        assert_eq!(draft.units.len(), 4);
        assert_eq!(draft.units[0].source_file, "www/data/Map002.json");
        assert_eq!(draft.units[0].line_number, 1);
        assert_eq!(draft.units[0].original_text, "Angel:");
        assert_eq!(draft.units[2].kind, TranslationUnitKind::MenuChoice);
        assert_eq!(draft.units[2].original_text, "Ask about the bell");
    }

    #[test]
    fn rpg_maker_json_with_utf8_bom_produces_units() {
        let root = temp_root("rpg_json_units_bom");
        write_file(
            &root.join("www/data/Map003.json"),
            "\u{feff}{\"events\":[null,{\"pages\":[{\"list\":[{\"code\":401,\"parameters\":[\"Hello from BOM JSON.\"]}]}]}]}",
        );
        let report = scan(&root, "RPG Maker", "safe_offline");

        let draft = draft_translation_project(&report).expect("draft translation project");
        let _ = fs::remove_dir_all(&root);

        assert!(draft.project_creation_allowed);
        assert!(draft.blockers.is_empty());
        assert_eq!(draft.units.len(), 1);
        assert_eq!(draft.units[0].original_text, "Hello from BOM JSON.");
    }

    #[test]
    fn tyranoscript_scenario_extracts_text_and_speaker_units() {
        let root = temp_root("tyrano_units");
        write_file(
            &root.join("data/scenario/scene1.ks"),
            "; comment\n*start\n地の文です。\n#ミナ\nこんにちは[r]私は[emb exp=\"f.name\"]です[p]\n@jump target=*end\n[cm]\n",
        );
        let report = scan(&root, "TyranoScript", "safe_offline");

        let draft = draft_translation_project(&report).expect("draft translation project");
        let _ = fs::remove_dir_all(&root);

        assert!(draft.project_creation_allowed);
        assert!(draft.patch_build_allowed);
        assert_eq!(draft.units.len(), 2);
        assert_eq!(draft.units[0].kind, TranslationUnitKind::Narration);
        assert_eq!(draft.units[0].speaker, None);
        assert_eq!(draft.units[0].original_text, "地の文です。");
        assert_eq!(draft.units[1].kind, TranslationUnitKind::SpeakerDialogue);
        assert_eq!(draft.units[1].speaker.as_deref(), Some("ミナ"));
        assert_eq!(
            draft.units[1].original_text,
            "こんにちは[r]私は[emb exp=\"f.name\"]です[p]"
        );
        assert!(draft
            .units
            .iter()
            .all(|unit| unit.source_file == "data/scenario/scene1.ks"));
    }

    #[test]
    fn tyranoscript_extractor_skips_commands_labels_comments_and_pure_tags() {
        let root = temp_root("tyrano_skips");
        write_file(
            &root.join("data/scenario/scene1.ks"),
            "; \"comment\"\n*label\n@chara_show name=\"ミナ\"\n[cm]\n[wait time=500]\n表示する本文\n",
        );
        let report = scan(&root, "tyranoscript", "safe_offline");

        let draft = draft_translation_project(&report).expect("draft translation project");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(draft.units.len(), 1);
        assert_eq!(draft.units[0].original_text, "表示する本文");
        assert!(draft.warnings.is_empty());
    }

    /// Each line as "speaker|text".
    fn read_lines(relative_path: &str, content: &str) -> Vec<String> {
        parse_document(relative_path, content)
            .lines
            .iter()
            .map(|line| {
                format!(
                    "{}|{}",
                    line.unit.speaker.as_deref().unwrap_or_default(),
                    line.unit.text
                )
            })
            .collect()
    }

    #[test]
    fn tyranoscript_code_is_never_read_as_text_and_names_end_with_their_lines() {
        let content = [
            "[iscript]",
            "tf.message = \"Hello there\";",
            "[endscript]",
            "[html top=10]",
            "<p>Menu text</p>",
            "[endhtml]",
            "/*",
            "An old note",
            "*/",
            "#Mina:smile",
            "Good evening.[p]",
            "#",
            "The door opens.[p]",
            "#&f.name",
            "I am someone.[p]",
            "[glink text=\"Open the door\" target=\"*open\" color=\"blue\"]",
            "@glink text=\"Go home\" target=*home",
            "[chara_new name=\"mina\" storage=\"mina.png\" jname=\"Mina\"]",
            "[playbgm storage=\"a.ogg\"][wait time=100]",
        ]
        .join("\n");

        let lines = read_lines("data/scenario/scene1.ks", &content);

        assert_eq!(
            lines,
            [
                "Mina|Good evening.[p]",
                "|The door opens.[p]",
                "|I am someone.[p]",
                "|[glink text=\"Open the door\" target=\"*open\" color=\"blue\"]",
                "|@glink text=\"Go home\" target=*home",
            ]
        );
        assert_eq!(
            tyrano_script_text_lines(&content)
                .into_iter()
                .collect::<Vec<_>>(),
            [11, 13, 15, 16, 17],
            "the patch writer changes only these lines"
        );
    }

    #[test]
    fn rpg_maker_lines_know_who_says_them() {
        let commands = [
            r#"{"code":101,"parameters":["Face",0,0,2,"Mina"]}"#,
            r#"{"code":401,"parameters":["Good evening."]}"#,
            r#"{"code":101,"parameters":["",0,0,2,""]}"#,
            r#"{"code":401,"parameters":["The wind blows."]}"#,
            r#"{"code":101,"parameters":["",0,0,2]}"#,
            r#"{"code":401,"parameters":["\\C[2]Angel\\C[0]:"]}"#,
            r#"{"code":401,"parameters":["You came."]}"#,
            r#"{"code":401,"parameters":["Really: you did."]}"#,
            r#"{"code":101,"parameters":["",0,0,2]}"#,
            r#"{"code":401,"parameters":["【ミナ】"]}"#,
            r#"{"code":401,"parameters":["こんばんは。"]}"#,
            r#"{"code":101,"parameters":["",0,0,2]}"#,
            r#"{"code":401,"parameters":["\\n<Ryou>Wait!"]}"#,
            r#"{"code":102,"parameters":[["[Leave]","Stay"],0]}"#,
            r#"{"code":355,"parameters":["$gameVariables.setValue(1, 'text')"]}"#,
            r#"{"code":405,"parameters":["Once upon a time."]}"#,
        ];
        let map = format!(
            r#"{{"events":[null,{{"pages":[{{"list":[{}]}}]}}]}}"#,
            commands.join(",")
        );

        assert_eq!(
            read_lines("data/Map001.json", &map),
            [
                "|Mina",
                "Mina|Good evening.",
                "|The wind blows.",
                "|\\C[2]Angel\\C[0]:",
                "Angel|You came.",
                "Angel|Really: you did.",
                "|【ミナ】",
                "ミナ|こんばんは。",
                "Ryou|\\n<Ryou>Wait!",
                "|[Leave]",
                "|Stay",
                "|Once upon a time.",
            ]
        );
    }

    #[test]
    fn rpg_maker_mz_files_of_any_size_are_read_from_the_data_folder() {
        let root = temp_root("rpg_mz_large");
        let list = |text: &str| format!(r#"[{{"code":401,"parameters":["{text}"]}}]"#);
        let note = "n".repeat(5 * 1024 * 1024);
        write_file(
            &root.join("data/Map001.json"),
            &format!(
                r#"{{"note":"{note}","events":[null,{{"pages":[{{"list":{}}}]}}]}}"#,
                list("A long road.")
            ),
        );
        write_file(
            &root.join("data/CommonEvents.json"),
            &format!(r#"[null,{{"list":{}}}]"#, list("A shared line.")),
        );
        write_file(
            &root.join("data/Troops.json"),
            &format!(
                r#"[null,{{"pages":[{{"list":{}}}]}}]"#,
                list("A fight starts.")
            ),
        );
        write_file(&root.join("data/System.json"), r#"{"gameTitle":"Title"}"#);

        let report = scan(&root, "rpg_maker", "safe_offline");
        let draft = draft_translation_project(&report).expect("draft translation project");
        let _ = fs::remove_dir_all(&root);

        assert!(draft.project_creation_allowed, "{:?}", draft.blockers);
        let mut texts = draft
            .units
            .iter()
            .map(|unit| unit.original_text.as_str())
            .collect::<Vec<_>>();
        texts.sort_unstable();
        assert_eq!(texts, ["A fight starts.", "A long road.", "A shared line."]);
    }

    #[test]
    fn tyranoscript_extractor_does_not_modify_source_files() {
        let root = temp_root("tyrano_read_only");
        let source = root.join("data/scenario/scene1.ks");
        let content = "#ミナ\nこんにちは[r]\n";
        write_file(&source, content);
        let before = fs::read_to_string(&source).expect("read before");
        let report = scan(&root, "TyranoScript", "safe_offline");

        let draft = draft_translation_project(&report).expect("draft translation project");
        let after = fs::read_to_string(&source).expect("read after");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(before, after);
        assert_eq!(draft.units.len(), 1);
        assert_eq!(draft.units[0].speaker.as_deref(), Some("ミナ"));
    }

    #[test]
    fn blocked_readiness_states_produce_no_extractable_units() {
        let cases = [
            ("archive", "renpy", "safe_offline", "game/archive.rpa"),
            ("unsupported", "unknown", "safe_offline", "game/script.rpy"),
            (
                "unsafe",
                "renpy",
                "online_or_anti_cheat_risk",
                "game/script.rpy",
            ),
        ];

        for (name, engine, safety, path) in cases {
            let root = temp_root(name);
            write_file(&root.join(path), "label start:\n    \"Source\"\n");
            let report = scan(&root, engine, safety);
            let draft = draft_translation_project(&report).expect("draft translation project");
            let _ = fs::remove_dir_all(&root);

            assert_eq!(draft.draft_state, TranslationProjectDraftState::Blocked);
            assert!(draft.units.is_empty());
        }
    }

    #[test]
    fn unit_ids_are_stable_for_unchanged_source_and_change_with_text() {
        let root = temp_root("unit_id");
        let source = root.join("game/script.rpy");
        write_file(&source, "label start:\n    \"First text.\"\n");

        let first = draft(&root);
        let second = draft(&root);
        write_file(&source, "label start:\n    \"Changed text.\"\n");
        let third = draft(&root);
        let _ = fs::remove_dir_all(&root);

        assert_eq!(first.units[0].unit_id, second.units[0].unit_id);
        assert_ne!(first.units[0].unit_id, third.units[0].unit_id);
    }

    #[test]
    fn extractor_does_not_modify_fixture_source_files() {
        let root = temp_root("read_only");
        let source = root.join("game/script.rpy");
        let content = "label start:\n    \"Read only.\"\n";
        write_file(&source, content);
        let before = fs::read_to_string(&source).expect("read before");

        let draft = draft(&root);
        let after = fs::read_to_string(&source).expect("read after");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(before, after);
        assert_eq!(draft.units.len(), 1);
    }
}
