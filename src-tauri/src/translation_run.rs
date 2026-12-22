//! What a whole-game translation run knows and saves while it works, whichever AI translates, and
//! the run that translates with Gemini.

use crate::token_validation;
use crate::translation_job::{
    self, TranslationJob, TranslationJobFrozenUnit as Unit,
    TranslationJobUnitTranslationResult as UnitResult,
};
use crate::translator::cache::TranslationCache;
use crate::translator::client::{BatchTranslationInput, RejectedTranslation, K4_PROMPT_VERSION};
use crate::translator::gemini::{
    GeminiNotice, GeminiOutcome, GeminiRequest, GeminiScene, GeminiStop, GeminiTranslator,
    GEMINI_PROMPT_VERSION,
};
use crate::{
    k4_deterministic_translation_with_character_metadata, k4_frozen_text_by_unit,
    k4_generation_result_is_accepted, translation_job_error, K4JobContext, K4UnitCounts,
    K4_CONTEXT_PREVIOUS_LINES,
};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use tokio_util::sync::CancellationToken;

/// Why a line has no translation: a code and the reason.
pub(crate) type LineFailure = (&'static str, String);

/// What one line came to, and what produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LineOutcome {
    pub(crate) text: Result<String, LineFailure>,
    pub(crate) model_id: Option<String>,
    pub(crate) prompt_version: Option<u32>,
}

/// The lines of a run: what is translated, what other lines can reuse, and the counts the
/// progress shows.
pub(crate) struct RunLedger<'a> {
    job: &'a TranslationJob,
    pub(crate) context: K4JobContext<'a>,
    frozen_text_by_unit: HashMap<&'a str, &'a str>,
    display_name_by_speaker: HashMap<String, String>,
    pub(crate) accepted: HashMap<String, UnitResult>,
    /// Translation memory: the first accepted unit of each text and speaker.
    memory: HashMap<(&'a str, Option<&'a str>), &'a str>,
    /// The AI this run translates with.
    pub(crate) provider_id: String,
    pub(crate) model_id: String,
    pub(crate) results: Vec<UnitResult>,
    pub(crate) counts: K4UnitCounts,
}

impl<'a> RunLedger<'a> {
    /// `accepted` holds the saved translations the run starts with, and `requested` the lines it
    /// covers.
    pub(crate) fn new(
        job: &'a TranslationJob,
        context: K4JobContext<'a>,
        display_name_by_speaker: HashMap<String, String>,
        accepted: HashMap<String, UnitResult>,
        requested: &[&'a Unit],
        (provider_id, model_id): (String, String),
    ) -> Self {
        let frozen_text_by_unit = k4_frozen_text_by_unit(job);
        let mut memory = HashMap::new();
        for &unit in &context.ordered_units {
            if accepted.contains_key(&unit.unit_id) {
                memory
                    .entry(context.memory_key(unit))
                    .or_insert(unit.unit_id.as_str());
            }
        }
        let results = requested
            .iter()
            .filter_map(|unit| accepted.get(&unit.unit_id).cloned())
            .collect::<Vec<_>>();
        let mut counts = K4UnitCounts::default();
        for result in &results {
            counts.add(&frozen_text_by_unit, result);
        }
        Self {
            job,
            context,
            frozen_text_by_unit,
            display_name_by_speaker,
            accepted,
            memory,
            provider_id,
            model_id,
            results,
            counts,
        }
    }

    /// The translation of a line that needs no AI: a copied one, a speaker's name, or a text
    /// that was translated before for the same speaker.
    pub(crate) fn known(&self, unit: &'a Unit) -> Option<LineOutcome> {
        if let Some(text) = k4_deterministic_translation_with_character_metadata(
            &unit.frozen_text,
            &self.display_name_by_speaker,
        ) {
            return Some(LineOutcome {
                text: Ok(text),
                model_id: Some(self.model_id.clone()),
                prompt_version: Some(K4_PROMPT_VERSION),
            });
        }
        let source = self
            .memory
            .get(&self.context.memory_key(unit))
            .and_then(|source_unit_id| self.accepted.get(*source_unit_id))?;
        Some(LineOutcome {
            text: Ok(source.validation.as_ref()?.translated_output.clone()),
            model_id: source.model_id.clone(),
            prompt_version: source.prompt_version,
        })
    }

    /// Saves the outcome of every group; the lines of one group share it.
    pub(crate) fn save(
        &mut self,
        cache: &Mutex<TranslationCache>,
        settled: Vec<(Vec<&'a Unit>, LineOutcome)>,
    ) -> Result<(), String> {
        let mut units = Vec::new();
        let mut results = Vec::new();
        for (group, outcome) in settled {
            for unit in group {
                let mut result = match &outcome.text {
                    Ok(text) => translation_job::translation_result_from_model_output(
                        unit,
                        text.clone(),
                        Some(format!(
                            "{}:{}:{}",
                            self.provider_id, self.model_id, unit.unit_id
                        )),
                    ),
                    Err((code, reason)) => {
                        translation_job::translation_result_from_provider_failure(
                            unit,
                            *code,
                            reason.clone(),
                        )
                    }
                };
                result.model_id = outcome.model_id.clone();
                result.prompt_version = outcome.prompt_version;
                units.push(unit);
                results.push(result);
            }
        }
        if results.is_empty() {
            return Ok(());
        }
        cache
            .lock()
            .map_err(|error| error.to_string())?
            .upsert_translation_job_unit_results(&self.job.job_id, &results)
            .map_err(translation_job_error)?;
        for (unit, result) in units.into_iter().zip(results) {
            if k4_generation_result_is_accepted(&self.frozen_text_by_unit, &result) {
                self.memory
                    .entry(self.context.memory_key(unit))
                    .or_insert(unit.unit_id.as_str());
                self.accepted.insert(unit.unit_id.clone(), result.clone());
            }
            self.counts.add(&self.frozen_text_by_unit, &result);
            self.results.push(result);
        }
        Ok(())
    }
}

/// Lines in one Gemini request. A free key gets about 25 requests a day for each model, so a game
/// of a few thousand lines has to fit into that many.
const GEMINI_BATCH_LINES: usize = 80;
const GEMINI_BATCH_BYTES: usize = 24 * 1024;
/// Lines Google does not answer about are not split further: smaller parts would use up the day's
/// requests for a few lines.
const GEMINI_SMALLEST_PART_LINES: usize = 8;
/// A line whose answer fails the checks is asked once more, with the reason.
const TRIES_PER_LINE: u32 = 2;

/// What a Gemini run needs, told to the user before it starts.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct GeminiEstimate {
    lines: usize,
    requests: usize,
    /// What it costs with a key whose project pays; a free key costs nothing.
    paid_cost_usd: f64,
}

/// `texts` are the different lines to translate, in story order. The sizes are measured on RPG
/// Maker games; the price is the one of the first model in December 2026.
pub(crate) fn gemini_estimate<'a>(texts: impl Iterator<Item = &'a str>) -> GeminiEstimate {
    const BYTES_PER_TOKEN: f64 = 3.5;
    const PROMPT_TOKENS_PER_REQUEST: f64 = 900.0;
    const THINKING_TOKENS_PER_REQUEST: f64 = 1_200.0;
    const FRAME_TOKENS_PER_LINE: f64 = 30.0;
    const THAI_TOKENS_PER_SOURCE_TOKEN: f64 = 1.6;
    const USD_PER_INPUT_TOKEN: f64 = 1.5 / 1_000_000.0;
    const USD_PER_OUTPUT_TOKEN: f64 = 7.5 / 1_000_000.0;

    let (mut lines, mut requests, mut batch_lines, mut batch_bytes, mut bytes) = (0, 0, 0, 0, 0);
    for text in texts {
        if batch_lines == GEMINI_BATCH_LINES
            || batch_lines == 0
            || batch_bytes + text.len() > GEMINI_BATCH_BYTES
        {
            (requests, batch_lines, batch_bytes) = (requests + 1, 0, 0);
        }
        (lines, batch_lines, batch_bytes) = (lines + 1, batch_lines + 1, batch_bytes + text.len());
        bytes += text.len();
    }
    let (text, frame, requests_f64) = (
        bytes as f64 / BYTES_PER_TOKEN,
        lines as f64 * FRAME_TOKENS_PER_LINE,
        requests as f64,
    );
    let input = text + frame + requests_f64 * PROMPT_TOKENS_PER_REQUEST;
    let output =
        text * THAI_TOKENS_PER_SOURCE_TOKEN + frame + requests_f64 * THINKING_TOKENS_PER_REQUEST;
    GeminiEstimate {
        lines,
        requests,
        paid_cost_usd: input * USD_PER_INPUT_TOKEN + output * USD_PER_OUTPUT_TOKEN,
    }
}

/// What a Gemini run tells while it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeminiRunStep {
    /// A batch was saved.
    Saved,
    Notice(GeminiNotice),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GeminiRunEnd {
    Finished,
    Paused,
    /// Gemini cannot go on; the lines translated so far are saved.
    Stopped(GeminiStop),
}

/// Lines with the same text and speaker, which share one translation; the first one is sent.
struct Line<'a> {
    units: Vec<&'a Unit>,
    tries: u32,
    rejected: Option<RejectedTranslation>,
    failure: LineFailure,
}

impl Line<'_> {
    fn id(&self) -> &str {
        &self.units[0].unit_id
    }
}

/// Translates `remaining` with Gemini. Batches run across the game's files in story order, and a
/// line whose answer was rejected travels with the next batch, so it costs no request of its own.
pub(crate) async fn translate_with_gemini<'a>(
    ledger: &mut RunLedger<'a>,
    remaining: &[&'a Unit],
    translator: &mut GeminiTranslator,
    cache: &Mutex<TranslationCache>,
    cancel_token: &CancellationToken,
    report: &mut (dyn FnMut(&RunLedger<'a>, GeminiRunStep) + Send),
) -> Result<GeminiRunEnd, String> {
    let mut known = Vec::new();
    let mut queue: VecDeque<Line<'a>> = VecDeque::new();
    let mut line_by_key = HashMap::new();
    for &unit in remaining {
        if let Some(outcome) = ledger.known(unit) {
            known.push((vec![unit], outcome));
            continue;
        }
        let index = *line_by_key
            .entry(ledger.context.memory_key(unit))
            .or_insert(queue.len());
        match queue.get_mut(index) {
            Some(line) => line.units.push(unit),
            None => queue.push_back(Line {
                units: vec![unit],
                tries: 0,
                rejected: None,
                failure: ("cloud_line_missing", String::new()),
            }),
        }
    }
    ledger.save(cache, known)?;
    report(ledger, GeminiRunStep::Saved);

    // Lines to ask again, and parts of a batch Google did not answer, which go out on their own.
    let mut again: Vec<Line<'a>> = Vec::new();
    let mut parts: Vec<Vec<Line<'a>>> = Vec::new();
    loop {
        if cancel_token.is_cancelled() {
            return Ok(GeminiRunEnd::Paused);
        }
        let mut batch = match parts.pop() {
            Some(part) => part,
            None => next_batch(&mut again, &mut queue),
        };
        if batch.is_empty() {
            return Ok(GeminiRunEnd::Finished);
        }
        let request = gemini_request(ledger, &mut batch);
        let outcome = translator
            .translate(&request, cancel_token, &mut |notice| {
                report(ledger, GeminiRunStep::Notice(notice))
            })
            .await;
        let mut settled = Vec::new();
        let mut settle = |line: Line<'a>, text: Result<String, LineFailure>, model_id: &str| {
            settled.push((
                line.units,
                LineOutcome {
                    text,
                    model_id: Some(model_id.to_string()),
                    prompt_version: Some(GEMINI_PROMPT_VERSION),
                },
            ))
        };
        match outcome {
            Err(GeminiStop::Cancelled) => return Ok(GeminiRunEnd::Paused),
            Err(stop) => return Ok(GeminiRunEnd::Stopped(stop)),
            Ok(GeminiOutcome::Answered(mut answer)) => {
                ledger.model_id = answer.model_id.clone();
                let cut_short = answer.cut_short && !answer.translations.is_empty();
                for mut line in batch.into_iter().rev() {
                    let Some(text) = answer.translations.remove(line.id()) else {
                        // The answer ended before this line, which says nothing about the line.
                        if cut_short {
                            queue.push_front(line);
                            continue;
                        }
                        line.tries += 1;
                        if line.tries < TRIES_PER_LINE {
                            again.push(line);
                        } else {
                            let failure = line.failure.clone();
                            settle(line, Err(failure), &answer.model_id);
                        }
                        continue;
                    };
                    let frozen_text = line.units[0].frozen_text.as_str();
                    let text = token_validation::without_added_markup(frozen_text, &text);
                    match token_validation::validate_frozen_model_output(frozen_text, &text) {
                        Ok(()) => settle(line, Ok(text), &answer.model_id),
                        Err(rejection) => {
                            line.tries += 1;
                            line.failure = (
                                rejection.code(),
                                format!("The answer was rejected: {}", rejection.message()),
                            );
                            if line.tries < TRIES_PER_LINE {
                                line.rejected = Some(RejectedTranslation {
                                    translation: text,
                                    problem: rejection.message().to_string(),
                                });
                                again.push(line);
                            } else {
                                let failure = line.failure.clone();
                                settle(line, Err(failure), &answer.model_id);
                            }
                        }
                    }
                }
                // Back into story order.
                settled.reverse();
            }
            Ok(GeminiOutcome::Blocked(reason)) => {
                if batch.len() > GEMINI_SMALLEST_PART_LINES {
                    let second = batch.split_off(batch.len() / 2);
                    parts.push(second);
                    parts.push(batch);
                } else {
                    let model_id = translator.model().model_id;
                    for line in batch {
                        let failure = format!("Google did not answer about this line ({reason}).");
                        settle(line, Err(("cloud_blocked", failure)), model_id);
                    }
                }
            }
            Ok(GeminiOutcome::Unusable(detail)) => {
                let model_id = translator.model().model_id;
                for mut line in batch {
                    line.tries += 1;
                    if line.tries < TRIES_PER_LINE {
                        again.push(line);
                    } else {
                        settle(
                            line,
                            Err(("cloud_answer_unusable", detail.clone())),
                            model_id,
                        );
                    }
                }
            }
        }
        if !settled.is_empty() {
            ledger.save(cache, settled)?;
            report(ledger, GeminiRunStep::Saved);
        }
    }
}

/// The lines to ask again, then new ones, up to the limits of one request.
fn next_batch<'a>(again: &mut Vec<Line<'a>>, queue: &mut VecDeque<Line<'a>>) -> Vec<Line<'a>> {
    let mut batch = again
        .drain(..again.len().min(GEMINI_BATCH_LINES))
        .collect::<Vec<_>>();
    let mut bytes = batch.iter().map(line_bytes).sum::<usize>();
    while batch.len() < GEMINI_BATCH_LINES {
        let Some(next) = queue.front() else {
            break;
        };
        bytes += line_bytes(next);
        // A line larger than the limit still has to go out, alone.
        if bytes > GEMINI_BATCH_BYTES && !batch.is_empty() {
            break;
        }
        batch.extend(queue.pop_front());
    }
    batch
}

fn line_bytes(line: &Line<'_>) -> usize {
    line.units[0].frozen_text.len()
}

/// The request for `batch`, which is put into story order. Lines that follow each other in one
/// file form a scene, which starts with the lines before it.
fn gemini_request<'a>(ledger: &RunLedger<'a>, batch: &mut [Line<'a>]) -> GeminiRequest {
    let place = |line: &Line<'a>| ledger.context.order_index(line.units[0]);
    batch.sort_by_key(place);
    let mut request = GeminiRequest::default();
    let mut scene_lines: Vec<&Line<'a>> = Vec::new();
    let mut close_scene = |lines: &mut Vec<&Line<'a>>| {
        if lines.is_empty() {
            return;
        }
        let units = lines.iter().map(|line| line.units[0]).collect::<Vec<_>>();
        let context = ledger.context.batch_context(&units, &ledger.accepted);
        for entry in context.glossary {
            if !request.glossary.contains(&entry) {
                request.glossary.push(entry);
            }
        }
        request.scenes.push(GeminiScene {
            previous_lines: context.previous_lines,
            items: lines
                .drain(..)
                .map(|line| BatchTranslationInput {
                    rejected: line.rejected.clone(),
                    ..ledger.context.batch_input(line.units[0])
                })
                .collect(),
        });
    };
    for line in &*batch {
        let follows = scene_lines.last().is_none_or(|previous| {
            previous.units[0].source_file == line.units[0].source_file
                && place(line) - place(previous) <= K4_CONTEXT_PREVIOUS_LINES
        });
        if !follows {
            close_scene(&mut scene_lines);
        }
        scene_lines.push(line);
    }
    close_scene(&mut scene_lines);
    request
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k4_static_pipeline_status_tests::{profile_request, temp_root, write_file};
    use crate::translation_project::TranslationProjectDraft;
    use crate::translator::cache::CharacterMetadata;
    use crate::translator::gemini::tests::fast_translator;
    use crate::{k4_requested_units, prepare_k4_job, profiles, source_capability};
    use serde_json::{json, Value};
    use std::fs;
    use std::sync::Arc;

    /// A game whose maps hold the given lines, ready to be translated.
    struct Game {
        cache: Mutex<TranslationCache>,
        draft: TranslationProjectDraft,
        job: TranslationJob,
        characters: Vec<CharacterMetadata>,
    }

    /// `maps` holds the messages of each map file as (speaker name box or "", text).
    fn game(name: &str, maps: &[&[(&str, &str)]]) -> Game {
        let root = temp_root(name);
        for (index, messages) in maps.iter().enumerate() {
            let list = messages
                .iter()
                .flat_map(|(speaker, text)| {
                    [
                        json!({ "code": 101, "parameters": ["", 0, 0, 2, speaker] }),
                        json!({ "code": 401, "parameters": [text] }),
                    ]
                })
                .collect::<Vec<_>>();
            write_file(
                &root.join(format!("data/Map{:03}.json", index + 1)),
                &json!({ "events": [null, { "pages": [{ "list": list }] }] }).to_string(),
            );
        }
        let cache = TranslationCache::new_in_memory().expect("cache");
        let profile = cache
            .create_game_profile(profiles::CreateGameProfileRequest {
                engine: "rpg_maker".to_string(),
                ..profile_request(&root)
            })
            .expect("create profile")
            .profile;
        let report = source_capability::scan_source_capability(&profile).expect("scan");
        let draft = crate::translation_project::draft_translation_project(&report).expect("draft");
        let characters = cache
            .propose_character_metadata_from_units(&profile.profile_id, &draft.units)
            .expect("characters");
        let (job, _) =
            prepare_k4_job(&cache, &report, &draft, &HashMap::new()).expect("prepare job");
        let _ = fs::remove_dir_all(&root);
        Game {
            cache: Mutex::new(cache),
            draft,
            job,
            characters,
        }
    }

    /// The requests a stand-in Gemini got: the items of each scene as [id, text] pairs.
    type Asked = Arc<Mutex<Vec<Value>>>;

    /// A stand-in Gemini that answers each request with `reply(request number, payload)`.
    async fn gemini(
        reply: impl Fn(usize, &Value) -> (usize, String) + Send + Sync + 'static,
    ) -> (mockito::ServerGuard, Asked) {
        let mut server = mockito::Server::new_async().await;
        let asked: Asked = Arc::default();
        let reply = Arc::new(reply);
        let payload = |request: &mockito::Request| -> Value {
            let body: Value =
                serde_json::from_slice(request.body().expect("body")).expect("JSON body");
            serde_json::from_str(
                body["contents"][0]["parts"][0]["text"]
                    .as_str()
                    .expect("payload"),
            )
            .expect("JSON payload")
        };
        let (status_reply, status_asked) = (reply.clone(), asked.clone());
        let seen = asked.clone();
        server
            .mock("POST", mockito::Matcher::Any)
            .with_status_code_from_request(move |request| {
                status_reply(status_asked.lock().unwrap().len(), &payload(request)).0
            })
            .with_body_from_request(move |request| {
                let payload = payload(request);
                let mut seen = seen.lock().unwrap();
                let body = reply(seen.len(), &payload).1;
                seen.push(payload);
                body.into_bytes()
            })
            .create_async()
            .await;
        (server, asked)
    }

    fn items(payload: &Value) -> Vec<&Value> {
        payload["scenes"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|scene| scene["items"].as_array().into_iter().flatten())
            .collect()
    }

    /// An answer with `translate` of every item; an item it returns None for is left out.
    fn answer(payload: &Value, translate: impl Fn(&Value) -> Option<String>) -> (usize, String) {
        let translations = items(payload)
            .into_iter()
            .filter_map(|item| Some(json!({ "id": item["id"], "translation": translate(item)? })))
            .collect::<Vec<_>>();
        let text = json!({ "translations": translations }).to_string();
        (
            200,
            json!({ "candidates": [{ "content": { "parts": [{ "text": text }] }, "finishReason": "STOP" }] })
                .to_string(),
        )
    }

    fn thai(_: &Value) -> Option<String> {
        Some("คำแปลไทย".to_string())
    }

    async fn run(game: &Game, server: &mockito::ServerGuard) -> (GeminiRunEnd, K4UnitCounts) {
        let saved = game
            .cache
            .lock()
            .unwrap()
            .list_translation_job_unit_results(&game.job.job_id)
            .expect("saved results");
        let frozen = k4_frozen_text_by_unit(&game.job);
        let accepted = saved
            .into_iter()
            .filter(|result| k4_generation_result_is_accepted(&frozen, result))
            .map(|result| (result.unit_id.clone(), result))
            .collect::<HashMap<_, _>>();
        let context =
            K4JobContext::new(&game.job.frozen_units, &game.draft.units, &game.characters);
        let requested = k4_requested_units(&context.ordered_units, &accepted, None, None);
        let remaining = requested
            .iter()
            .copied()
            .filter(|unit| !accepted.contains_key(&unit.unit_id))
            .collect::<Vec<_>>();
        let mut ledger = RunLedger::new(
            &game.job,
            context,
            HashMap::new(),
            accepted,
            &requested,
            ("gemini".to_string(), "test".to_string()),
        );
        let end = translate_with_gemini(
            &mut ledger,
            &remaining,
            &mut fast_translator(&server.url()),
            &game.cache,
            &CancellationToken::new(),
            &mut |_, _| {},
        )
        .await
        .expect("run");
        (end, ledger.counts)
    }

    /// Saved results by original text: the accepted text, or the failure code.
    fn saved(game: &Game) -> HashMap<String, String> {
        let results = game
            .cache
            .lock()
            .unwrap()
            .list_translation_job_unit_results(&game.job.job_id)
            .expect("results");
        game.job
            .frozen_units
            .iter()
            .filter_map(|unit| {
                let result = results
                    .iter()
                    .find(|result| result.unit_id == unit.unit_id)?;
                let text = result.accepted_text.clone().unwrap_or_else(|| {
                    result
                        .failure
                        .as_ref()
                        .map_or_else(String::new, |failure| failure.code.clone())
                });
                Some((unit.original_text.clone(), text))
            })
            .collect()
    }

    #[test]
    fn the_estimate_counts_requests_the_way_the_run_fills_them() {
        let short = "Good evening.".to_string();
        let long = "x".repeat(GEMINI_BATCH_BYTES - 10);
        let estimate = |texts: &[&String]| gemini_estimate(texts.iter().map(|text| text.as_str()));

        assert_eq!(estimate(&[]).requests, 0);
        assert_eq!(estimate(&[&short; GEMINI_BATCH_LINES]).requests, 1);
        assert_eq!(estimate(&[&short; GEMINI_BATCH_LINES + 1]).requests, 2);
        assert_eq!(estimate(&[&short, &long, &short]).requests, 3);
        let game = estimate(&[&"A line of usual length here.".to_string(); 3_258]);
        assert_eq!((game.lines, game.requests), (3_258, 41));
        assert!((0.5..4.0).contains(&game.paid_cost_usd), "{game:?}");
    }

    #[tokio::test]
    async fn one_request_covers_several_files_and_each_text_is_asked_once() {
        let game = game(
            "gemini_files",
            &[
                &[
                    ("Mina", "Good evening."),
                    ("Ren", "................"),
                    ("Mina", "Good evening."),
                ],
                &[("Ren", "Who is there?"), ("Mina", "It is only me.")],
            ],
        );
        let (server, asked) = gemini(|_, payload| answer(payload, thai)).await;

        let (end, counts) = run(&game, &server).await;

        let asked = asked.lock().unwrap();
        assert_eq!(end, GeminiRunEnd::Finished);
        assert_eq!(asked.len(), 1, "{asked:#?}");
        let texts = items(&asked[0])
            .into_iter()
            .map(|item| item["text"].as_str().unwrap_or_default().to_string())
            .collect::<Vec<_>>();
        assert_eq!(
            texts,
            [
                "Mina",
                "Good evening.",
                "Ren",
                "Who is there?",
                "It is only me."
            ],
            "story order, without dots and repeated lines"
        );
        assert_eq!(asked[0]["scenes"].as_array().map(Vec::len), Some(2));
        assert_eq!(asked[0]["glossary"].as_array().map(Vec::len), Some(2));
        assert_eq!(counts.accepted, game.job.frozen_units.len());
        assert!(
            saved(&game)
                .iter()
                .all(|(text, saved)| saved == "คำแปลไทย"
                    || (text.starts_with("...") && saved == text))
        );
    }

    #[tokio::test]
    async fn a_rejected_line_travels_with_the_next_batch_and_fails_only_after_its_second_try() {
        let lines = (0..GEMINI_BATCH_LINES + 10)
            .map(|index| format!("Line number {index}."))
            .collect::<Vec<_>>();
        let messages = lines
            .iter()
            .map(|line| ("", line.as_str()))
            .collect::<Vec<_>>();
        let game = game("gemini_rejected", &[&messages]);
        let (server, asked) = gemini(|_, payload| {
            answer(payload, |item| {
                let repaired = item.get("rejected_translation").is_some();
                match item["text"].as_str() {
                    // Once wrong, then right; always wrong; left out once; always left out.
                    Some("Line number 3.") if !repaired => Some("Line number 3.".to_string()),
                    Some("Line number 4.") => Some("Line number 4.".to_string()),
                    Some("Line number 5.") if item["id"] == "u6" => None,
                    Some("Line number 6.") => None,
                    _ => thai(item),
                }
            })
        })
        .await;

        let (end, counts) = run(&game, &server).await;

        let asked = asked.lock().unwrap();
        assert_eq!(end, GeminiRunEnd::Finished);
        assert_eq!(asked.len(), 2, "no request only for the rejected lines");
        let second = items(&asked[1]);
        assert_eq!(second.len(), 4 + 10);
        assert_eq!(second[0]["text"], "Line number 3.");
        assert_eq!(second[0]["rejected_translation"], "Line number 3.");
        assert!(second[0]["problem"].is_string());
        assert_eq!(asked[1]["scenes"].as_array().map(Vec::len), Some(2));
        assert_eq!(
            asked[1]["scenes"][0]["context"].as_array().map(Vec::len),
            Some(3),
            "the lines before the scene come with their translations"
        );
        let saved = saved(&game);
        assert_eq!(saved["Line number 3."], "คำแปลไทย");
        assert_eq!(saved["Line number 4."], "output_identical_to_source");
        assert_eq!(saved["Line number 5."], "คำแปลไทย");
        assert_eq!(saved["Line number 6."], "cloud_line_missing");
        assert_eq!(counts.accepted, lines.len() - 2);
    }

    #[tokio::test]
    async fn the_lines_after_a_cut_go_out_with_the_next_request() {
        let lines = (0..60)
            .map(|index| format!("Long line number {index}."))
            .collect::<Vec<_>>();
        let messages = lines
            .iter()
            .map(|line| ("", line.as_str()))
            .collect::<Vec<_>>();
        let game = game("gemini_cut", &[&messages]);
        let (server, asked) = gemini(|number, payload| {
            if number > 0 {
                return answer(payload, thai);
            }
            // Ten whole lines, then the cut.
            let lines = (1..=10)
                .map(|id| format!(r#"{{"id":"u{id}","translation":"คำแปลไทย"}}"#))
                .collect::<Vec<_>>()
                .join(",");
            let text = format!(r#"{{"translations":[{lines},{{"id":"u11","transl"#);
            (200, json!({ "candidates": [{ "content": { "parts": [{ "text": text }] }, "finishReason": "MAX_TOKENS" }] }).to_string())
        })
        .await;

        let (end, counts) = run(&game, &server).await;

        let sizes = asked
            .lock()
            .unwrap()
            .iter()
            .map(|payload| items(payload).len())
            .collect::<Vec<_>>();
        assert_eq!(end, GeminiRunEnd::Finished);
        assert_eq!(sizes, [60, 50]);
        assert_eq!(counts.accepted, lines.len());
    }

    #[tokio::test]
    async fn lines_google_does_not_answer_are_found_by_splitting_the_batch() {
        let lines = (0..32)
            .map(|index| format!("Quiet line number {index}."))
            .collect::<Vec<_>>();
        let messages = lines
            .iter()
            .map(|line| ("", line.as_str()))
            .collect::<Vec<_>>();
        let game = game("gemini_blocked", &[&messages]);
        let (server, asked) = gemini(|_, payload| {
            if items(payload)
                .iter()
                .any(|item| item["text"] == "Quiet line number 20.")
            {
                (
                    200,
                    json!({ "promptFeedback": { "blockReason": "PROHIBITED_CONTENT" } })
                        .to_string(),
                )
            } else {
                answer(payload, thai)
            }
        })
        .await;

        let (end, counts) = run(&game, &server).await;

        assert_eq!(end, GeminiRunEnd::Finished);
        assert_eq!(asked.lock().unwrap().len(), 5);
        assert_eq!(counts.accepted, 24, "only the smallest part stays open");
        let saved = saved(&game);
        assert_eq!(saved["Quiet line number 20."], "cloud_blocked");
        assert_eq!(saved["Quiet line number 15."], "คำแปลไทย");
    }

    #[tokio::test]
    async fn the_next_run_goes_on_where_the_day_ended() {
        let lines = (0..GEMINI_BATCH_LINES * 2)
            .map(|index| format!("Story line number {index}."))
            .collect::<Vec<_>>();
        let messages = lines
            .iter()
            .map(|line| ("", line.as_str()))
            .collect::<Vec<_>>();
        let game = game("gemini_day", &[&messages]);
        fn used_up() -> (usize, String) {
            (429, json!({ "error": { "code": 429, "message": "Quota exceeded.", "details": [{ "violations": [{ "quotaId": "GenerateRequestsPerDayPerProjectPerModel-FreeTier", "quotaValue": "25" }] }] } }).to_string())
        }
        let (today, _) = gemini(|number, payload| {
            if number == 0 {
                answer(payload, thai)
            } else {
                used_up()
            }
        })
        .await;
        let (tomorrow, asked) = gemini(|_, payload| answer(payload, thai)).await;

        let (first_end, first) = run(&game, &today).await;
        let saved_today = saved(&game).len();
        let (second_end, second) = run(&game, &tomorrow).await;

        assert!(
            matches!(first_end, GeminiRunEnd::Stopped(GeminiStop::DailyLimit(_))),
            "{first_end:?}"
        );
        assert_eq!(first.accepted, GEMINI_BATCH_LINES);
        assert_eq!(
            saved_today, GEMINI_BATCH_LINES,
            "a line that was not answered is not saved as failed"
        );
        assert_eq!(second_end, GeminiRunEnd::Finished);
        assert_eq!(second.accepted, lines.len());
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!(
            asked[0]["scenes"][0]["context"].as_array().map(Vec::len),
            Some(K4_CONTEXT_PREVIOUS_LINES)
        );
    }
}
