//! Deterministic token freezing and translation output validation for K2.4 Slice 5.

use crate::source_capability::{
    is_rpg_maker_data_source_path, is_tyrano_script_scenario_source_path,
};
use crate::translation_project::TranslationUnitDraft;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const TOKEN_PREFIX: &str = "KOTONE_TOKEN_";
const UNIT_HASH_LEN: usize = 16;
const TOKEN_ORDER_DIGITS: usize = 4;
const RPG_MAKER_SINGLE_CHAR_ESCAPE_CODES: [char; 11] =
    ['{', '}', '.', '|', '!', '>', '<', '^', '$', 'G', '\\'];
/// Font codes of common message plugins that take no argument (reset, bold, italic).
const RPG_MAKER_PLUGIN_ESCAPE_CODES: [&str; 3] = ["fr", "fb", "fi"];
const MIN_SOURCE_LETTERS_FOR_SCRIPT_CHECKS: usize = 3;
const MIN_TARGET_SCRIPT_LETTER_PERCENT: usize = 50;
/// TyranoScript commands that draw their `text` attribute, and whether it is a choice button.
const TYRANO_TEXT_ATTRIBUTE_TAGS: [(&str, bool); 4] = [
    ("glink", true),
    ("ptext", false),
    ("mtext", false),
    ("dialog", false),
];
const MAX_OUTPUT_LENGTH_MULTIPLIER: usize = 4;
const OUTPUT_LENGTH_ALLOWANCE_CHARS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrozenTokenKind {
    RenpyInterpolation,
    TyranoScriptTag,
    FormatPlaceholder,
    EscapedMarker,
    RpgMakerEscapeCode,
}

/// Reason a model output was rejected before it is unfrozen and stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelOutputRejection {
    Empty,
    IdenticalToSource,
    NotTargetScript,
    ContainsSourceScript,
    MixedScriptWord,
    TooLong,
    TokensMismatch,
    NotATranslation,
}

impl ModelOutputRejection {
    pub fn code(self) -> &'static str {
        match self {
            Self::Empty => "output_empty",
            Self::IdenticalToSource => "output_identical_to_source",
            Self::NotTargetScript => "output_not_target_script",
            Self::ContainsSourceScript => "output_contains_source_script",
            Self::MixedScriptWord => "output_mixed_script_word",
            Self::TooLong => "output_too_long",
            Self::TokensMismatch => "output_tokens_mismatch",
            Self::NotATranslation => "output_not_a_translation",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "The model returned an empty translation.",
            Self::IdenticalToSource => "The model returned the source line unchanged.",
            Self::NotTargetScript => "Less than half of the letters in the translation are Thai.",
            Self::ContainsSourceScript => {
                "The translation still contains Japanese kana or CJK ideographs."
            }
            Self::MixedScriptWord => {
                "The translation contains a word that mixes Latin and Thai letters."
            }
            Self::TooLong => "The translation is far longer than the source line.",
            Self::TokensMismatch => {
                "The translation dropped, changed, reordered or added a protected placeholder."
            }
            Self::NotATranslation => {
                "The model wrote a note or a refusal instead of only the translation."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenValidationStatus {
    NotValidated,
    Valid,
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenValidationErrorCode {
    EmptyOutput,
    MissingToken,
    UnknownToken,
    TokenOrderChanged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenTranslationUnit {
    pub unit_id: String,
    pub original_text: String,
    pub frozen_text: String,
    pub token_map: Vec<FrozenToken>,
    pub token_shape_hash: String,
    pub validation_status: TokenValidationStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrozenToken {
    pub token: String,
    pub original: String,
    pub kind: FrozenTokenKind,
    pub order: usize,
    pub source_start_byte: usize,
    pub source_end_byte: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationOutputValidationResult {
    pub unit_id: String,
    pub validation_status: TokenValidationStatus,
    pub usable_for_patch_build: bool,
    pub translated_output: String,
    pub unfrozen_text: Option<String>,
    pub errors: Vec<TokenValidationError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenValidationError {
    pub code: TokenValidationErrorCode,
    pub message: String,
    pub token: Option<String>,
    pub expected_order: Option<usize>,
    pub actual_order: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProtectedSpan {
    original: String,
    kind: FrozenTokenKind,
    start: usize,
    end: usize,
}

pub fn freeze_translation_unit(unit: &TranslationUnitDraft) -> FrozenTranslationUnit {
    let spans = protected_spans(unit);
    let unit_hash = unit_token_hash(unit);
    let mut frozen_text = String::new();
    let mut token_map = Vec::with_capacity(spans.len());
    let mut cursor = 0;

    for (index, span) in spans.iter().enumerate() {
        frozen_text.push_str(&unit.original_text[cursor..span.start]);
        let token = format!(
            "{TOKEN_PREFIX}{}_{:0width$}",
            &unit_hash[..UNIT_HASH_LEN],
            index + 1,
            width = TOKEN_ORDER_DIGITS
        );
        frozen_text.push_str(&token);
        token_map.push(FrozenToken {
            token,
            original: span.original.clone(),
            kind: span.kind,
            order: index + 1,
            source_start_byte: span.start,
            source_end_byte: span.end,
        });
        cursor = span.end;
    }
    frozen_text.push_str(&unit.original_text[cursor..]);

    FrozenTranslationUnit {
        unit_id: unit.unit_id.clone(),
        original_text: unit.original_text.clone(),
        frozen_text,
        token_shape_hash: token_shape_hash(unit, &token_map),
        token_map,
        validation_status: TokenValidationStatus::NotValidated,
    }
}

/// Replaces the protected spans written in a translated line with the tokens of
/// `token_map`, in token order. A span that is missing or out of order stays as
/// written, so the output checks reject the line.
pub fn freeze_text_with_token_map(text: &str, token_map: &[FrozenToken]) -> String {
    let mut frozen = String::with_capacity(text.len());
    let mut rest = text;
    for entry in token_map {
        let Some(start) = rest.find(&entry.original) else {
            break;
        };
        frozen.push_str(&rest[..start]);
        frozen.push_str(&entry.token);
        rest = &rest[start + entry.original.len()..];
    }
    frozen.push_str(rest);
    frozen
}

pub fn validate_translation_output(
    frozen_unit: &FrozenTranslationUnit,
    translated_output: &str,
) -> TranslationOutputValidationResult {
    let mut errors = Vec::new();
    if translated_output.trim().is_empty() {
        errors.push(TokenValidationError {
            code: TokenValidationErrorCode::EmptyOutput,
            message: "Translated output is empty after trimming.".to_string(),
            token: None,
            expected_order: None,
            actual_order: None,
        });
    }

    let actual_tokens = extract_kotone_tokens(translated_output);
    let expected_tokens: Vec<String> = frozen_unit
        .token_map
        .iter()
        .map(|entry| entry.token.clone())
        .collect();
    let expected_set: BTreeSet<&str> = expected_tokens.iter().map(String::as_str).collect();
    let actual_set: BTreeSet<&str> = actual_tokens.iter().map(String::as_str).collect();

    for expected in &expected_tokens {
        if !actual_set.contains(expected.as_str()) {
            let expected_order = frozen_unit
                .token_map
                .iter()
                .find(|entry| entry.token == *expected)
                .map(|entry| entry.order);
            errors.push(TokenValidationError {
                code: TokenValidationErrorCode::MissingToken,
                message: "Frozen token is missing from translated output.".to_string(),
                token: Some(expected.clone()),
                expected_order,
                actual_order: None,
            });
        }
    }

    for (index, actual) in actual_tokens.iter().enumerate() {
        if !expected_set.contains(actual.as_str()) {
            errors.push(TokenValidationError {
                code: TokenValidationErrorCode::UnknownToken,
                message: "Translated output contains an unknown or mutated Kotone token."
                    .to_string(),
                token: Some(actual.clone()),
                expected_order: None,
                actual_order: Some(index + 1),
            });
        }
    }

    if errors.is_empty() && actual_tokens != expected_tokens {
        errors.push(TokenValidationError {
            code: TokenValidationErrorCode::TokenOrderChanged,
            message: "Frozen token order or count changed in translated output.".to_string(),
            token: None,
            expected_order: None,
            actual_order: None,
        });
    }

    let validation_status = if errors.is_empty() {
        TokenValidationStatus::Valid
    } else {
        TokenValidationStatus::Invalid
    };
    let unfrozen_text = (validation_status == TokenValidationStatus::Valid)
        .then(|| unfreeze_validated_output(frozen_unit, translated_output));

    TranslationOutputValidationResult {
        unit_id: frozen_unit.unit_id.clone(),
        validation_status,
        usable_for_patch_build: validation_status == TokenValidationStatus::Valid,
        translated_output: translated_output.to_string(),
        unfrozen_text,
        errors,
    }
}

/// Checks a model output while its placeholder tokens are still frozen. The target
/// script is Thai, the only K4 target language. A line with nothing to translate skips the
/// script checks.
pub fn validate_frozen_model_output(
    frozen_source: &str,
    frozen_output: &str,
) -> Result<(), ModelOutputRejection> {
    if frozen_output.trim().is_empty() {
        return Err(ModelOutputRejection::Empty);
    }
    if extract_kotone_tokens(frozen_output) != extract_kotone_tokens(frozen_source) {
        return Err(ModelOutputRejection::TokensMismatch);
    }

    let source_text = text_without_kotone_tokens(frozen_source);
    let output_text = text_without_kotone_tokens(frozen_output);
    if needs_translation(frozen_source) {
        let source_text = without_addresses(&source_text);
        let output_text = without_addresses(&output_text);
        let source_letters = source_text.chars().filter(|ch| ch.is_alphabetic()).count();
        // Both prompts ask the model to return a line that is already Thai unchanged.
        if source_letters >= MIN_SOURCE_LETTERS_FOR_SCRIPT_CHECKS
            && !is_mostly_thai_letters(&source_text)
            && without_whitespace(frozen_output) == without_whitespace(frozen_source)
        {
            return Err(ModelOutputRejection::IdenticalToSource);
        }
        // Short lines skip the ratio check, but Latin-only output for them (a choice
        // such as "No" kept as "No", or "はい" returned as "Yes") is still not Thai.
        let output_is_latin_without_thai =
            output_text.chars().any(is_latin_letter) && !output_text.chars().any(is_thai_script);
        if output_is_latin_without_thai
            || (source_letters >= MIN_SOURCE_LETTERS_FOR_SCRIPT_CHECKS
                && !is_mostly_thai_letters(&output_text))
        {
            return Err(ModelOutputRejection::NotTargetScript);
        }
        if output_text.chars().any(is_kana_or_cjk_letter) {
            return Err(ModelOutputRejection::ContainsSourceScript);
        }
        if has_mixed_latin_thai_word(&output_text) {
            return Err(ModelOutputRejection::MixedScriptWord);
        }
        if talks_about_the_task(&source_text, &output_text) {
            return Err(ModelOutputRejection::NotATranslation);
        }
    }

    let max_output_chars =
        source_text.chars().count() * MAX_OUTPUT_LENGTH_MULTIPLIER + OUTPUT_LENGTH_ALLOWANCE_CHARS;
    if output_text.chars().count() > max_output_chars {
        return Err(ModelOutputRejection::TooLong);
    }
    Ok(())
}

/// False for a line that reads the same in every language: punctuation, numbers, a web or
/// e-mail address, or a single Latin letter such as a key name.
pub fn needs_translation(frozen_text: &str) -> bool {
    let text = without_addresses(&text_without_kotone_tokens(frozen_text));
    let mut letters = text.chars().filter(|ch| ch.is_alphabetic());
    match (letters.next(), letters.next()) {
        (None, _) => false,
        (Some(letter), None) => !is_latin_letter(letter),
        (Some(_), Some(_)) => true,
    }
}

/// `text` without its web and e-mail addresses, which are not words to translate.
fn without_addresses(text: &str) -> String {
    let mut kept = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let run_len = rest
            .find(|ch: char| !ch.is_ascii_graphic())
            .unwrap_or(rest.len());
        if run_len == 0 {
            let next = next_char_boundary(rest, 0);
            kept.push_str(&rest[..next]);
            rest = &rest[next..];
            continue;
        }
        let run = &rest[..run_len];
        if !is_address(run) {
            kept.push_str(run);
        }
        rest = &rest[run_len..];
    }
    kept
}

fn is_address(word: &str) -> bool {
    let is_email = || {
        word.split_once('@').is_some_and(|(name, host)| {
            !name.is_empty() && host.trim_end_matches('.').contains('.')
        })
    };
    word.contains("://") || word.to_ascii_lowercase().contains("www.") || is_email()
}

/// True when the model explains, comments on or refuses the task. A source line that itself
/// talks about a note or a translation is left alone.
fn talks_about_the_task(source_text: &str, output_text: &str) -> bool {
    const TASK_PHRASES: [&str; 7] = [
        "ไม่สามารถแปล",
        "หมายเหตุ:",
        "(หมายเหตุ",
        "คำแปล:",
        "ในฐานะ ai",
        "ในฐานะโมเดลภาษา",
        "as an ai",
    ];
    const SOURCE_TOPICS: [&str; 7] = ["note", "translat", "memo", "注", "訳", "メモ", "翻"];
    let source = source_text.to_lowercase();
    let output = output_text.to_lowercase();
    TASK_PHRASES.iter().any(|phrase| output.contains(phrase))
        && !SOURCE_TOPICS.iter().any(|topic| source.contains(topic))
}

/// Model output without the command characters and line breaks the model added on its own. Every
/// supported engine reads at least one of them as a command, for example `[...]` in
/// TyranoScript, so each becomes plain text; one the source line also uses stays.
pub fn without_added_markup(frozen_source: &str, output: &str) -> String {
    let source_has = |ch: char| frozen_source.contains(ch);
    let mut plain = String::with_capacity(output.len());
    for ch in output.trim().chars() {
        match ch {
            '[' | '{' if !source_has(ch) => plain.push('('),
            ']' | '}' if !source_has(ch) => plain.push(')'),
            '\\' if !source_has(ch) => {}
            '\n' | '\r' if !source_has(ch) => {
                if !plain.ends_with(' ') {
                    plain.push(' ');
                }
            }
            _ => plain.push(ch),
        }
    }
    plain
}

/// Replaces every placeholder token with a space so tokens never count as letters
/// and still separate the words around them.
pub(crate) fn text_without_kotone_tokens(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut remainder = text;
    for token in extract_kotone_tokens(text) {
        let Some(start) = remainder.find(&token) else {
            break;
        };
        output.push_str(&remainder[..start]);
        output.push(' ');
        remainder = &remainder[start + token.len()..];
    }
    output.push_str(remainder);
    output
}

fn without_whitespace(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

fn is_thai_script(ch: char) -> bool {
    ('\u{0E00}'..='\u{0E7F}').contains(&ch) && !('\u{0E50}'..='\u{0E59}').contains(&ch)
}

fn is_latin_letter(ch: char) -> bool {
    ch.is_ascii_alphabetic() || (ch.is_alphabetic() && ('\u{00C0}'..='\u{024F}').contains(&ch))
}

pub(crate) fn is_mostly_thai_letters(text: &str) -> bool {
    let letters = text.chars().filter(|ch| ch.is_alphabetic()).count();
    let thai_letters = text
        .chars()
        .filter(|ch| ch.is_alphabetic() && is_thai_script(*ch))
        .count();
    letters > 0 && thai_letters * 100 >= letters * MIN_TARGET_SCRIPT_LETTER_PERCENT
}

fn is_kana_or_cjk_letter(ch: char) -> bool {
    ch.is_alphabetic()
        && matches!(
            ch,
            '\u{3040}'..='\u{30FF}'
                | '\u{31F0}'..='\u{31FF}'
                | '\u{FF66}'..='\u{FF9F}'
                | '\u{3400}'..='\u{4DBF}'
                | '\u{4E00}'..='\u{9FFF}'
                | '\u{F900}'..='\u{FAFF}'
                | '\u{20000}'..='\u{2FFFF}'
        )
}

fn has_mixed_latin_thai_word(text: &str) -> bool {
    text.chars().zip(text.chars().skip(1)).any(|(left, right)| {
        (is_latin_letter(left) && is_thai_script(right))
            || (is_thai_script(left) && is_latin_letter(right))
    })
}

fn unfreeze_validated_output(
    frozen_unit: &FrozenTranslationUnit,
    translated_output: &str,
) -> String {
    let mut output = translated_output.to_string();
    // The text of a command's attribute, as in `[glink text="..."]`, must not close its quotes.
    for (quote, replacement) in [('"', "”"), ('\'', "’")] {
        let opens_attribute = frozen_unit.token_map.iter().any(|entry| {
            entry.kind == FrozenTokenKind::TyranoScriptTag && entry.original.ends_with(quote)
        });
        if opens_attribute {
            output = output.replace(quote, replacement);
        }
    }
    for entry in &frozen_unit.token_map {
        output = output.replace(&entry.token, &entry.original);
    }
    output
}

fn protected_spans(unit: &TranslationUnitDraft) -> Vec<ProtectedSpan> {
    let text = &unit.original_text;
    let is_tyrano_script = is_tyrano_script_scenario_source_path(&unit.source_file);
    let is_rpg_maker = is_rpg_maker_data_source_path(&unit.source_file);
    // A line that is one command drawing its text is frozen around that text.
    let text_attribute = is_tyrano_script
        .then(|| tyrano_text_attribute(text, 0))
        .flatten()
        .filter(|attribute| attribute.tag_end == text.len());
    let mut spans = Vec::new();
    let mut cursor = 0;
    if let Some(attribute) = text_attribute {
        spans.push(tyrano_tag_part(text, 0, attribute.value_start));
        cursor = attribute.value_start;
    }
    while cursor < text.len() {
        if let Some(attribute) = text_attribute.filter(|found| found.value_end == cursor) {
            spans.push(tyrano_tag_part(text, cursor, attribute.tag_end));
            break;
        }
        let rest = &text[cursor..];
        if let Some(span) = is_rpg_maker
            .then(|| rpg_maker_escape_code(text, cursor))
            .flatten()
        {
            cursor = span.end;
            spans.push(span);
            continue;
        }
        if let Some(marker) = escaped_marker(rest, cursor) {
            cursor = marker.end;
            spans.push(marker);
            continue;
        }
        // RPG Maker shows square brackets as they are, so a choice such as `[Leave]` is text.
        let bracket_span = if is_tyrano_script {
            tyrano_script_tag_span(text, cursor)
        } else if is_rpg_maker {
            None
        } else {
            bracket_placeholder(text, cursor, '[', ']', FrozenTokenKind::RenpyInterpolation)
        };
        if let Some(span) = bracket_span {
            cursor = span.end;
            spans.push(span);
            continue;
        }
        if let Some(span) =
            bracket_placeholder(text, cursor, '{', '}', FrozenTokenKind::FormatPlaceholder)
        {
            cursor = span.end;
            spans.push(span);
            continue;
        }
        cursor = next_char_boundary(text, cursor);
    }
    spans
}

/// `text` without its RPG Maker escape codes, as the player reads it.
pub(crate) fn without_rpg_maker_codes(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut cursor = 0;
    while cursor < text.len() {
        if let Some(code) = rpg_maker_escape_code(text, cursor) {
            cursor = code.end;
            continue;
        }
        let next = next_char_boundary(text, cursor);
        plain.push_str(&text[cursor..next]);
        cursor = next;
    }
    plain
}

/// RPG Maker MV/MZ message escape codes: `\Letters[arg]`, `\Letters<arg>` and the
/// single-character codes. `\\` is matched as one code, so the text after an
/// escaped backslash is never read as another code, as in the engine itself.
fn rpg_maker_escape_code(text: &str, cursor: usize) -> Option<ProtectedSpan> {
    let after_backslash = text[cursor..].strip_prefix('\\')?;
    let letters_len = after_backslash
        .bytes()
        .take_while(u8::is_ascii_alphabetic)
        .count();
    let code_len = (letters_len > 0)
        .then(|| rpg_maker_code_argument_len(&after_backslash[letters_len..]))
        .flatten()
        .map(|argument_len| letters_len + argument_len)
        .or_else(|| {
            let first = after_backslash.chars().next()?;
            RPG_MAKER_SINGLE_CHAR_ESCAPE_CODES
                .contains(&first)
                .then_some(first.len_utf8())
        })
        .or_else(|| {
            RPG_MAKER_PLUGIN_ESCAPE_CODES
                .iter()
                .find(|code| {
                    after_backslash
                        .get(..code.len())
                        .is_some_and(|start| start.eq_ignore_ascii_case(code))
                })
                .map(|code| code.len())
        })?;
    let end = cursor + '\\'.len_utf8() + code_len;
    Some(ProtectedSpan {
        original: text[cursor..end].to_string(),
        kind: FrozenTokenKind::RpgMakerEscapeCode,
        start: cursor,
        end,
    })
}

fn rpg_maker_code_argument_len(rest: &str) -> Option<usize> {
    let open = rest.chars().next()?;
    let close = match open {
        '[' => ']',
        '<' => '>',
        _ => return None,
    };
    let content_start = open.len_utf8();
    let content_len = rest[content_start..].find(close)?;
    let content = &rest[content_start..content_start + content_len];
    if content.is_empty() || content.contains(open) || content.contains('\n') {
        return None;
    }
    Some(content_start + content_len + close.len_utf8())
}

/// End of the TyranoScript tag that starts at `start`. Brackets nest, so the `]` in
/// `[eval exp="f.list[0]=1"]` does not close the tag.
fn tyrano_tag_end(text: &str, start: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, ch) in text[start..].char_indices() {
        match ch {
            '[' => depth += 1,
            ']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(start + offset + ch.len_utf8());
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

fn tyrano_tag_part(text: &str, start: usize, end: usize) -> ProtectedSpan {
    ProtectedSpan {
        original: text[start..end].to_string(),
        kind: FrozenTokenKind::TyranoScriptTag,
        start,
        end,
    }
}

/// Every `[...]` in a scenario is a command or a macro, whatever its name is written in.
fn tyrano_script_tag_span(text: &str, cursor: usize) -> Option<ProtectedSpan> {
    let end = tyrano_tag_end(text, cursor)?;
    let content = &text[cursor + '['.len_utf8()..end - ']'.len_utf8()];
    (!content.trim().is_empty()).then(|| tyrano_tag_part(text, cursor, end))
}

/// True when a scenario line holds only commands and shows no text of its own.
pub(crate) fn tyrano_line_is_only_tags(line: &str) -> bool {
    let mut rest = line.trim();
    while !rest.is_empty() {
        let Some(end) = tyrano_tag_end(rest, 0) else {
            return false;
        };
        rest = rest[end..].trim_start();
    }
    true
}

/// A TyranoScript command that draws its quoted `text` attribute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TyranoTextAttribute {
    pub(crate) tag_end: usize,
    pub(crate) is_choice: bool,
    value_start: usize,
    value_end: usize,
}

impl TyranoTextAttribute {
    pub(crate) fn value<'a>(&self, text: &'a str) -> &'a str {
        &text[self.value_start..self.value_end]
    }
}

/// Reads `[glink ... text="..." ...]`, or the same command written as the line `@glink ...`,
/// at `start`. An unquoted value is not read, because a translation with a space would end it.
pub(crate) fn tyrano_text_attribute(text: &str, start: usize) -> Option<TyranoTextAttribute> {
    let (tag_end, content_end) = if text[start..].starts_with('@') {
        (text.len(), text.len())
    } else {
        let end = tyrano_tag_end(text, start)?;
        (end, end - ']'.len_utf8())
    };
    let content_start = start + 1;
    let content = &text[content_start..content_end];
    let name_start = content.len() - content.trim_start().len();
    let name_len = content[name_start..].find(char::is_whitespace)?;
    let name = &content[name_start..name_start + name_len];
    let (_, is_choice) = TYRANO_TEXT_ATTRIBUTE_TAGS
        .iter()
        .find(|(tag, _)| *tag == name)?;

    let mut cursor = name_start + name_len;
    while cursor < content.len() {
        cursor += content[cursor..].len() - content[cursor..].trim_start().len();
        let rest = &content[cursor..];
        let key_len = rest.find(|ch: char| ch == '=' || ch.is_whitespace())?;
        let after_key = rest[key_len..].trim_start();
        let Some(value) = after_key.strip_prefix('=').map(str::trim_start) else {
            cursor += key_len;
            continue;
        };
        let value_offset = content.len() - value.len();
        let quote = value.chars().next().filter(|ch| matches!(ch, '"' | '\''));
        let (inner_start, inner_end, next) = match quote {
            Some(quote) => {
                let inner_start = value_offset + quote.len_utf8();
                let inner_end = inner_start + content[inner_start..].find(quote)?;
                (inner_start, inner_end, inner_end + quote.len_utf8())
            }
            None => {
                let end = value_offset + value.find(char::is_whitespace).unwrap_or(value.len());
                (value_offset, end, end)
            }
        };
        if &rest[..key_len] == "text" {
            return quote.map(|_| TyranoTextAttribute {
                tag_end,
                is_choice: *is_choice,
                value_start: content_start + inner_start,
                value_end: content_start + inner_end,
            });
        }
        cursor = next;
    }
    None
}

fn escaped_marker(rest: &str, cursor: usize) -> Option<ProtectedSpan> {
    ["\\n", "\\t", "\\\""]
        .iter()
        .find(|marker| rest.starts_with(**marker))
        .map(|marker| ProtectedSpan {
            original: (*marker).to_string(),
            kind: FrozenTokenKind::EscapedMarker,
            start: cursor,
            end: cursor + marker.len(),
        })
}

fn bracket_placeholder(
    text: &str,
    cursor: usize,
    open: char,
    close: char,
    kind: FrozenTokenKind,
) -> Option<ProtectedSpan> {
    let rest = &text[cursor..];
    if !rest.starts_with(open) {
        return None;
    }
    if open == '{' && (rest.starts_with("{{") || text[..cursor].ends_with('{')) {
        return None;
    }
    let close_offset = rest[open.len_utf8()..].find(close)?;
    let end = cursor + open.len_utf8() + close_offset + close.len_utf8();
    if open == '{' && text[end..].starts_with('}') {
        return None;
    }
    let content_start = cursor + open.len_utf8();
    let content_end = end - close.len_utf8();
    let content = &text[content_start..content_end];
    if !is_simple_placeholder_name(content) {
        return None;
    }
    Some(ProtectedSpan {
        original: text[cursor..end].to_string(),
        kind,
        start: cursor,
        end,
    })
}

fn is_simple_placeholder_name(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '_' || first.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

fn next_char_boundary(text: &str, cursor: usize) -> usize {
    text[cursor..]
        .chars()
        .next()
        .map(|ch| cursor + ch.len_utf8())
        .unwrap_or(text.len())
}

fn extract_kotone_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut search_start = 0;
    while let Some(relative_start) = text[search_start..].find(TOKEN_PREFIX) {
        let start = search_start + relative_start;
        let end = deterministic_kotone_token_end(text, start)
            .unwrap_or_else(|| greedy_token_end(text, start));
        tokens.push(text[start..end].to_string());
        search_start = end;
    }
    tokens
}

/// Tokens have a fixed shape, so a token ends after its order digits even when a
/// letter or digit follows directly, as in a frozen `\C[2]Alice` or `Hello[r]World`.
fn deterministic_kotone_token_end(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let hash_start = start + TOKEN_PREFIX.len();
    let hash_end = hash_start + UNIT_HASH_LEN;
    let order_start = hash_end + 1;
    let order_end = order_start + TOKEN_ORDER_DIGITS;
    let is_token = order_end <= bytes.len()
        && bytes[hash_start..hash_end]
            .iter()
            .all(u8::is_ascii_hexdigit)
        && bytes[hash_end] == b'_'
        && bytes[order_start..order_end].iter().all(u8::is_ascii_digit);
    is_token.then_some(order_end)
}

fn greedy_token_end(text: &str, start: usize) -> usize {
    let mut end = start;
    for (offset, ch) in text[start..].char_indices() {
        if offset == 0 {
            end = start + ch.len_utf8();
            continue;
        }
        if ch == '_' || ch.is_ascii_alphanumeric() {
            end = start + offset + ch.len_utf8();
        } else {
            break;
        }
    }
    end
}

fn unit_token_hash(unit: &TranslationUnitDraft) -> String {
    hash_parts(&[&unit.unit_id, &unit.original_text])
}

fn token_shape_hash(unit: &TranslationUnitDraft, token_map: &[FrozenToken]) -> String {
    let mut parts = vec![unit.unit_id.as_str(), unit.original_text.as_str()];
    for entry in token_map {
        parts.push(entry.token.as_str());
        parts.push(entry.original.as_str());
    }
    hash_parts(&parts)
}

fn hash_parts(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{:02X}", byte))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::translation_project::TranslationUnitKind;

    fn unit(unit_id: &str, original_text: &str) -> TranslationUnitDraft {
        TranslationUnitDraft {
            unit_id: unit_id.to_string(),
            kind: TranslationUnitKind::Narration,
            source_file: "game/script.rpy".to_string(),
            line_number: 1,
            original_text: original_text.to_string(),
            speaker: None,
            source_fingerprint_sha256: "source-fingerprint".to_string(),
        }
    }

    fn tyrano_unit(unit_id: &str, original_text: &str) -> TranslationUnitDraft {
        TranslationUnitDraft {
            source_file: "data/scenario/scene1.ks".to_string(),
            ..unit(unit_id, original_text)
        }
    }

    fn rpg_maker_unit(unit_id: &str, original_text: &str) -> TranslationUnitDraft {
        TranslationUnitDraft {
            source_file: "www/data/Map001.json".to_string(),
            ..unit(unit_id, original_text)
        }
    }

    fn frozen_tokens(frozen: &FrozenTranslationUnit) -> Vec<String> {
        frozen
            .token_map
            .iter()
            .map(|entry| entry.token.clone())
            .collect()
    }

    fn assert_error(result: &TranslationOutputValidationResult, code: TokenValidationErrorCode) {
        assert!(
            result.errors.iter().any(|error| error.code == code),
            "expected {code:?}, got {:?}",
            result.errors
        );
    }

    #[test]
    fn written_markup_is_frozen_with_the_unit_tokens_in_order() {
        let frozen =
            freeze_translation_unit(&rpg_maker_unit("unit_markup", "\\C[2]Hello\\C[0], \\N[1]!"));
        let tokens = frozen_tokens(&frozen);

        assert_eq!(
            freeze_text_with_token_map("\\C[2]สวัสดี\\C[0] \\N[1]!", &frozen.token_map),
            format!("{}สวัสดี{} {}!", tokens[0], tokens[1], tokens[2])
        );
        let missing_middle = freeze_text_with_token_map("\\C[2]สวัสดี \\N[1]!", &frozen.token_map);
        assert_eq!(
            validate_frozen_model_output(&frozen.frozen_text, &missing_middle),
            Err(ModelOutputRejection::TokensMismatch)
        );
        let reordered = freeze_text_with_token_map("\\N[1] \\C[2]สวัสดี\\C[0]", &frozen.token_map);
        assert_eq!(
            validate_frozen_model_output(&frozen.frozen_text, &reordered),
            Err(ModelOutputRejection::TokensMismatch)
        );
    }

    #[test]
    fn plain_text_without_protected_spans_validates_and_unfreezes() {
        let unit = unit("unit_plain", "Hello world.");
        let frozen = freeze_translation_unit(&unit);
        let validation = validate_translation_output(&frozen, "สวัสดี");

        assert_eq!(frozen.frozen_text, "Hello world.");
        assert!(frozen.token_map.is_empty());
        assert_eq!(validation.validation_status, TokenValidationStatus::Valid);
        assert_eq!(validation.unfrozen_text.as_deref(), Some("สวัสดี"));
    }

    #[test]
    fn renpy_interpolation_token_is_frozen_and_restored_exactly() {
        let unit = unit("unit_name", "Hello [name].");
        let frozen = freeze_translation_unit(&unit);
        let token = &frozen.token_map[0].token;

        let result = validate_translation_output(&frozen, &format!("สวัสดี {token}."));

        assert_eq!(frozen.token_map[0].original, "[name]");
        assert_eq!(result.validation_status, TokenValidationStatus::Valid);
        assert_eq!(result.unfrozen_text.as_deref(), Some("สวัสดี [name]."));
    }

    #[test]
    fn an_answer_about_the_task_is_not_a_translation() {
        for output in [
            "ขออภัย ฉันไม่สามารถแปลข้อความนี้ได้",
            "สวัสดีตอนเย็น (หมายเหตุ: ผู้พูดสุภาพ)",
            "คำแปล: สวัสดีตอนเย็น",
        ] {
            assert_eq!(
                validate_frozen_model_output("Good evening to you.", output),
                Err(ModelOutputRejection::NotATranslation),
                "{output}"
            );
        }
        assert_eq!(
            validate_frozen_model_output("Note: the key is gone.", "หมายเหตุ: กุญแจหายไปแล้ว"),
            Ok(()),
            "a line that is about a note keeps its word"
        );
    }

    #[test]
    fn markup_the_model_added_becomes_plain_text() {
        assert_eq!(
            without_added_markup("Good evening.", " สวัสดี [ยิ้ม]\nทุกคน\\ {จบ} "),
            "สวัสดี (ยิ้ม) ทุกคน (จบ)"
        );
        assert_eq!(
            without_added_markup("[Leave]", "[ออกไป]"),
            "[ออกไป]",
            "brackets of the line itself stay"
        );
    }

    #[test]
    fn a_choice_in_brackets_is_text_in_rpg_maker_and_a_tag_in_tyranoscript() {
        let rpg_maker = freeze_translation_unit(&rpg_maker_unit("choice", "[Leave]"));
        let tyrano = freeze_translation_unit(&tyrano_unit("tag", "Go[Leave]"));

        assert_eq!(rpg_maker.frozen_text, "[Leave]");
        assert!(rpg_maker.token_map.is_empty());
        assert_eq!(tyrano.token_map.len(), 1);
    }

    #[test]
    fn the_text_of_a_tyranoscript_choice_button_is_translated_inside_its_command() {
        let frozen = freeze_translation_unit(&tyrano_unit(
            "glink",
            "[glink text=\"Open the door\" target=\"*open\"]",
        ));
        let output = frozen
            .frozen_text
            .replace("Open the door", "เปิด \"ประตู\" เลย");

        let result = validate_translation_output(&frozen, &output);

        assert!(frozen.frozen_text.contains("Open the door"));
        assert!(!frozen.frozen_text.contains("glink"));
        assert_eq!(
            result.unfrozen_text.as_deref(),
            Some("[glink text=\"เปิด ”ประตู” เลย\" target=\"*open\"]"),
            "a quote in the translation cannot end the attribute"
        );
    }

    #[test]
    fn tyranoscript_tags_with_attributes_are_frozen_and_restored_exactly() {
        let unit = tyrano_unit(
            "unit_tyrano_tags",
            "こんにちは[r]私は[emb exp=\"f.name\"]です[p]",
        );
        let frozen = freeze_translation_unit(&unit);
        let first = &frozen.token_map[0].token;
        let second = &frozen.token_map[1].token;
        let third = &frozen.token_map[2].token;

        let result =
            validate_translation_output(&frozen, &format!("สวัสดี{first}ฉันคือ{second}{third}"));

        assert_eq!(frozen.token_map.len(), 3);
        assert_eq!(frozen.token_map[0].kind, FrozenTokenKind::TyranoScriptTag);
        assert_eq!(frozen.token_map[1].original, "[emb exp=\"f.name\"]");
        assert_eq!(result.validation_status, TokenValidationStatus::Valid);
        assert_eq!(
            result.unfrozen_text.as_deref(),
            Some("สวัสดี[r]ฉันคือ[emb exp=\"f.name\"][p]")
        );
    }

    #[test]
    fn multiple_tokens_must_preserve_order() {
        let unit = unit("unit_many", "Hello [name], you have {count} items.");
        let frozen = freeze_translation_unit(&unit);
        let first = &frozen.token_map[0].token;
        let second = &frozen.token_map[1].token;

        let valid = validate_translation_output(&frozen, &format!("{first} มี {second} รายการ"));
        let invalid = validate_translation_output(&frozen, &format!("{second} มีของ {first}"));

        assert_eq!(valid.validation_status, TokenValidationStatus::Valid);
        assert_error(&invalid, TokenValidationErrorCode::TokenOrderChanged);
    }

    #[test]
    fn missing_token_rejects_output() {
        let unit = unit("unit_missing", "Hello [name].");
        let frozen = freeze_translation_unit(&unit);

        let result = validate_translation_output(&frozen, "สวัสดี");

        assert_eq!(result.validation_status, TokenValidationStatus::Invalid);
        assert_error(&result, TokenValidationErrorCode::MissingToken);
    }

    #[test]
    fn mutated_token_rejects_output() {
        let unit = unit("unit_mutated", "Hello [name].");
        let frozen = freeze_translation_unit(&unit);
        let mutated = frozen.token_map[0].token.replace("_0001", "_9999");

        let result = validate_translation_output(&frozen, &format!("สวัสดี {mutated}"));

        assert_eq!(result.validation_status, TokenValidationStatus::Invalid);
        assert_error(&result, TokenValidationErrorCode::MissingToken);
        assert_error(&result, TokenValidationErrorCode::UnknownToken);
    }

    #[test]
    fn extra_unknown_token_rejects_output() {
        let unit = unit("unit_extra", "Hello world.");
        let frozen = freeze_translation_unit(&unit);

        let result = validate_translation_output(&frozen, "สวัสดี KOTONE_TOKEN_UNKNOWN_0001");

        assert_eq!(result.validation_status, TokenValidationStatus::Invalid);
        assert_error(&result, TokenValidationErrorCode::UnknownToken);
    }

    #[test]
    fn empty_translated_output_rejects() {
        let unit = unit("unit_empty", "Hello world.");
        let frozen = freeze_translation_unit(&unit);

        let result = validate_translation_output(&frozen, "   ");

        assert_eq!(result.validation_status, TokenValidationStatus::Invalid);
        assert_error(&result, TokenValidationErrorCode::EmptyOutput);
    }

    #[test]
    fn token_map_is_deterministic_for_unchanged_unit_text() {
        let unit = unit("unit_stable", "Hello [name] {count}.");

        let first = freeze_translation_unit(&unit);
        let second = freeze_translation_unit(&unit);

        assert_eq!(first.token_map, second.token_map);
        assert_eq!(first.token_shape_hash, second.token_shape_hash);
    }

    #[test]
    fn escaped_markers_round_trip_after_validation() {
        let unit = unit("unit_escaped", "Line one\\nLine two \\\"quoted\\\".");
        let frozen = freeze_translation_unit(&unit);
        let first = &frozen.token_map[0].token;
        let second = &frozen.token_map[1].token;
        let third = &frozen.token_map[2].token;

        let result =
            validate_translation_output(&frozen, &format!("หนึ่ง{first}สอง {second}อ้าง{third}"));

        assert_eq!(frozen.token_map.len(), 3);
        assert_eq!(result.validation_status, TokenValidationStatus::Valid);
        assert_eq!(
            result.unfrozen_text.as_deref(),
            Some("หนึ่ง\\nสอง \\\"อ้าง\\\"")
        );
    }

    #[test]
    fn different_unit_ids_or_text_do_not_collide_silently() {
        let first = freeze_translation_unit(&unit("unit_a", "Hello [name]."));
        let second = freeze_translation_unit(&unit("unit_b", "Hello [name]."));
        let third = freeze_translation_unit(&unit("unit_a", "Goodbye [name]."));

        assert_ne!(first.token_map[0].token, second.token_map[0].token);
        assert_ne!(first.token_map[0].token, third.token_map[0].token);
        let result =
            validate_translation_output(&first, &format!("สวัสดี {}", second.token_map[0].token));
        assert_eq!(result.validation_status, TokenValidationStatus::Invalid);
    }

    #[test]
    fn invalid_output_is_not_eligible_for_patch_build() {
        let unit = unit("unit_patch", "Hello [name].");
        let frozen = freeze_translation_unit(&unit);

        let result = validate_translation_output(&frozen, "สวัสดี");

        assert_eq!(result.validation_status, TokenValidationStatus::Invalid);
        assert!(!result.usable_for_patch_build);
        assert!(result.unfrozen_text.is_none());
    }

    #[test]
    fn rpg_maker_color_codes_are_frozen_and_restored_exactly() {
        let unit = rpg_maker_unit("unit_rpg_color", "\\C[2]魔王城\\C[0]へ向かいますか？");
        let frozen = freeze_translation_unit(&unit);
        let tokens = frozen_tokens(&frozen);

        let result = validate_translation_output(
            &frozen,
            &format!("จะไปที่{}ปราสาทจอมมาร{}ไหม?", tokens[0], tokens[1]),
        );

        assert_eq!(frozen.token_map.len(), 2);
        assert_eq!(frozen.token_map[0].original, "\\C[2]");
        assert_eq!(frozen.token_map[1].original, "\\C[0]");
        assert!(frozen
            .token_map
            .iter()
            .all(|entry| entry.kind == FrozenTokenKind::RpgMakerEscapeCode));
        assert!(!frozen.frozen_text.contains('\\'));
        assert_eq!(result.validation_status, TokenValidationStatus::Valid);
        assert_eq!(
            result.unfrozen_text.as_deref(),
            Some("จะไปที่\\C[2]ปราสาทจอมมาร\\C[0]ไหม?")
        );
    }

    #[test]
    fn rpg_maker_escape_code_families_round_trip_byte_identically() {
        let codes = [
            "\\N[1]",
            "\\n[1]",
            "\\V[3]",
            "\\I[64]",
            "\\FS[24]",
            "\\PX[10]",
            "\\n<Name>",
            "\\{",
            "\\}",
            "\\.",
            "\\|",
            "\\!",
            "\\>",
            "\\<",
            "\\^",
            "\\$",
            "\\G",
            "\\\\",
        ];
        let original_text = codes.join("あ");
        let unit = rpg_maker_unit("unit_rpg_families", &original_text);
        let frozen = freeze_translation_unit(&unit);
        let originals = frozen
            .token_map
            .iter()
            .map(|entry| entry.original.as_str())
            .collect::<Vec<_>>();

        let output = frozen_tokens(&frozen).join("ก");
        let result = validate_translation_output(&frozen, &output);

        assert_eq!(originals, codes);
        assert_eq!(result.validation_status, TokenValidationStatus::Valid);
        assert_eq!(result.unfrozen_text, Some(codes.join("ก")));
    }

    #[test]
    fn rpg_maker_escaped_backslash_is_not_read_as_a_following_code() {
        let unit = rpg_maker_unit("unit_rpg_backslash", "\\\\C[2]");
        let frozen = freeze_translation_unit(&unit);

        assert_eq!(frozen.token_map.len(), 1);
        assert_eq!(frozen.token_map[0].original, "\\\\");
        assert!(frozen.frozen_text.ends_with("C[2]"));
    }

    #[test]
    fn rpg_maker_codes_are_not_frozen_for_other_engines() {
        let frozen = freeze_translation_unit(&unit("unit_renpy_backslash", "\\C[2]Hello"));

        assert!(frozen.token_map.is_empty());
    }

    #[test]
    fn model_output_missing_rpg_maker_code_is_rejected_as_token_mismatch() {
        let unit = rpg_maker_unit("unit_rpg_missing", "\\C[2]魔王城\\C[0]へ向かいますか？");
        let frozen = freeze_translation_unit(&unit);
        let tokens = frozen_tokens(&frozen);

        let rejection = validate_frozen_model_output(
            &frozen.frozen_text,
            &format!("{}จะไปที่ปราสาทจอมมารไหม?", tokens[0]),
        );

        assert_eq!(rejection, Err(ModelOutputRejection::TokensMismatch));
        assert_eq!(
            ModelOutputRejection::TokensMismatch.code(),
            "output_tokens_mismatch"
        );
    }

    #[test]
    fn model_output_with_unknown_or_reordered_tokens_is_rejected() {
        let frozen =
            freeze_translation_unit(&unit("unit_tokens", "Hello [name], you have {count}."));
        let tokens = frozen_tokens(&frozen);

        let reordered = validate_frozen_model_output(
            &frozen.frozen_text,
            &format!("{} มี {} สวัสดี", tokens[1], tokens[0]),
        );
        let unknown = validate_frozen_model_output(
            &frozen.frozen_text,
            &format!(
                "สวัสดี {} มี {} KOTONE_TOKEN_UNKNOWN_0003",
                tokens[0], tokens[1]
            ),
        );
        let duplicated = validate_frozen_model_output(
            &frozen.frozen_text,
            &format!("สวัสดี {0} {0} มี {1}", tokens[0], tokens[1]),
        );

        assert_eq!(reordered, Err(ModelOutputRejection::TokensMismatch));
        assert_eq!(unknown, Err(ModelOutputRejection::TokensMismatch));
        assert_eq!(duplicated, Err(ModelOutputRejection::TokensMismatch));
    }

    #[test]
    fn model_output_empty_after_trim_is_rejected() {
        assert_eq!(
            validate_frozen_model_output("Hello there.", " \n "),
            Err(ModelOutputRejection::Empty)
        );
        assert_eq!(ModelOutputRejection::Empty.code(), "output_empty");
    }

    #[test]
    fn model_output_identical_to_source_ignoring_whitespace_is_rejected() {
        assert_eq!(
            validate_frozen_model_output("Hello there.", "Hello  there. "),
            Err(ModelOutputRejection::IdenticalToSource)
        );
        assert_eq!(
            validate_frozen_model_output("こんにちは", "こんにちは"),
            Err(ModelOutputRejection::IdenticalToSource)
        );
        assert_eq!(
            ModelOutputRejection::IdenticalToSource.code(),
            "output_identical_to_source"
        );
    }

    #[test]
    fn model_output_that_is_mostly_not_thai_is_rejected() {
        assert_eq!(
            validate_frozen_model_output("Good morning, everyone.", "Good morning to all of you!"),
            Err(ModelOutputRejection::NotTargetScript)
        );
        assert_eq!(
            validate_frozen_model_output("Good morning, everyone.", "..."),
            Err(ModelOutputRejection::NotTargetScript)
        );
        assert_eq!(
            ModelOutputRejection::NotTargetScript.code(),
            "output_not_target_script"
        );
    }

    #[test]
    fn model_output_with_kana_or_kanji_left_is_rejected() {
        assert_eq!(
            validate_frozen_model_output("こんにちは、私はミナです。", "สวัสดีครับทุกคน 私はミナです"),
            Err(ModelOutputRejection::ContainsSourceScript)
        );
        assert_eq!(
            validate_frozen_model_output("はい", "はい"),
            Err(ModelOutputRejection::ContainsSourceScript)
        );
        assert_eq!(
            ModelOutputRejection::ContainsSourceScript.code(),
            "output_contains_source_script"
        );
    }

    #[test]
    fn model_output_with_mixed_latin_thai_word_is_rejected() {
        assert_eq!(
            validate_frozen_model_output("Hitori is here.", "ฮitori มาแล้วนะ"),
            Err(ModelOutputRejection::MixedScriptWord)
        );
        assert_eq!(
            ModelOutputRejection::MixedScriptWord.code(),
            "output_mixed_script_word"
        );
    }

    #[test]
    fn model_output_far_longer_than_source_is_rejected() {
        let output = "สวัสดี".repeat(20);

        assert_eq!(
            validate_frozen_model_output("Hi there.", &output),
            Err(ModelOutputRejection::TooLong)
        );
        assert_eq!(ModelOutputRejection::TooLong.code(), "output_too_long");
    }

    #[test]
    fn thai_output_with_arabic_numerals_is_accepted() {
        assert_eq!(
            validate_frozen_model_output(
                "You have 3 potions and 120 gold.",
                "คุณมียา 3 ขวดและทอง 120 เหรียญ"
            ),
            Ok(())
        );
    }

    #[test]
    fn thai_output_with_preserved_token_is_accepted() {
        let frozen = freeze_translation_unit(&unit("unit_token_ok", "Hello [name]."));
        let token = &frozen.token_map[0].token;

        assert_eq!(
            validate_frozen_model_output(&frozen.frozen_text, &format!("สวัสดี {token}")),
            Ok(())
        );
        assert_eq!(
            validate_frozen_model_output(&frozen.frozen_text, &format!("สวัสดี{token}จ้ะ")),
            Ok(())
        );
    }

    #[test]
    fn line_without_letters_identical_to_source_is_accepted() {
        assert_eq!(validate_frozen_model_output("……！？", "……！？"), Ok(()));
        assert_eq!(validate_frozen_model_output("・・・", "・・・"), Ok(()));
        assert_eq!(validate_frozen_model_output("100", "100"), Ok(()));
    }

    #[test]
    fn source_line_already_in_thai_may_return_unchanged() {
        assert_eq!(validate_frozen_model_output("สวัสดีครับ", "สวัสดีครับ"), Ok(()));
    }

    #[test]
    fn short_line_with_latin_only_output_is_rejected_as_not_thai() {
        assert_eq!(
            validate_frozen_model_output("No", "No"),
            Err(ModelOutputRejection::NotTargetScript)
        );
        assert_eq!(
            validate_frozen_model_output("はい", "Yes"),
            Err(ModelOutputRejection::NotTargetScript)
        );
        assert_eq!(validate_frozen_model_output("OK", "โอเค"), Ok(()));
        assert_eq!(validate_frozen_model_output("No", "ไม่"), Ok(()));
    }

    #[test]
    fn short_line_with_some_thai_skips_the_ratio_check() {
        assert_eq!(validate_frozen_model_output("HP", "HP ฟื้น"), Ok(()));
    }

    #[test]
    fn tokens_followed_directly_by_letters_or_digits_are_parsed_by_shape() {
        let alice = freeze_translation_unit(&rpg_maker_unit(
            "unit_rpg_alice",
            "\\C[2]Alice\\C[0] joined the party.",
        ));
        let alice_tokens = frozen_tokens(&alice);
        let potion = freeze_translation_unit(&rpg_maker_unit(
            "unit_rpg_potion",
            "\\I[64]Potion obtained!",
        ));
        let gold = freeze_translation_unit(&rpg_maker_unit("unit_rpg_gold", "\\C[2]100\\C[0]G"));
        let tyrano = freeze_translation_unit(&tyrano_unit("unit_tyrano_world", "Hello[r]World"));
        let tyrano_tokens = frozen_tokens(&tyrano);
        let alice_output = format!("{}อลิซ{} เข้าร่วมปาร์ตี้แล้ว", alice_tokens[0], alice_tokens[1]);

        assert_eq!(
            extract_kotone_tokens(&alice.frozen_text),
            alice_tokens,
            "{}",
            alice.frozen_text
        );
        assert_eq!(
            validate_frozen_model_output(&alice.frozen_text, &alice_output),
            Ok(())
        );
        assert_eq!(
            validate_translation_output(&alice, &alice_output).unfrozen_text,
            Some("\\C[2]อลิซ\\C[0] เข้าร่วมปาร์ตี้แล้ว".to_string())
        );
        assert_eq!(
            validate_frozen_model_output(
                &potion.frozen_text,
                &format!("ได้รับ {}ยาฟื้นพลัง!", frozen_tokens(&potion)[0])
            ),
            Ok(())
        );
        assert_eq!(
            extract_kotone_tokens(&gold.frozen_text),
            frozen_tokens(&gold)
        );
        assert_eq!(
            validate_frozen_model_output(
                &tyrano.frozen_text,
                &format!("สวัสดี{}โลก", tyrano_tokens[0])
            ),
            Ok(())
        );
    }

    #[test]
    fn name_wrapped_in_codes_counts_as_a_line_with_letters() {
        let frozen = freeze_translation_unit(&rpg_maker_unit("unit_rpg_name", "\\C[2]Alice\\C[0]"));

        assert!(needs_translation(&frozen.frozen_text));
        assert_eq!(
            validate_frozen_model_output(&frozen.frozen_text, &frozen.frozen_text),
            Err(ModelOutputRejection::IdenticalToSource)
        );
    }

    #[test]
    fn letters_inside_tokens_do_not_count_as_line_letters() {
        let frozen = freeze_translation_unit(&rpg_maker_unit("unit_rpg_dots", "\\C[2]……\\C[0]"));

        assert!(!needs_translation(&frozen.frozen_text));
        assert!(needs_translation("Hello"));
        assert_eq!(
            validate_frozen_model_output(&frozen.frozen_text, &frozen.frozen_text),
            Ok(())
        );
    }
}
