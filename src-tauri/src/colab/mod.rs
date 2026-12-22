//! Translation in a Google Colab notebook.
//!
//! Kotone writes one notebook file that holds the game's open lines and the script that translates
//! them. The user runs it in Colab and gets a result file, which Kotone checks line by line like
//! any other AI's answers. Nothing connects the two computers, because Colab allows neither web
//! services nor proxies on its machines.

use crate::token_validation;
use crate::translation_job::TranslationJobFrozenUnit as Unit;
use crate::translation_run::{LineOutcome, RunLedger};
use crate::translator::client::{BatchGlossaryEntry, BATCH_TRANSLATION_PROMPT, K4_PROMPT_VERSION};
use crate::K4_CONTEXT_PREVIOUS_LINES;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const COLAB_URL: &str = "https://colab.research.google.com/";
const SCRIPT: &str = include_str!("kotone_colab.py");
const WORK_PLACEHOLDER: &str = "{{KOTONE_WORK}}";
const RESULT_FORMAT: &str = "kotone-colab-result";
const RESULT_VERSION: u32 = 1;
/// Far above the result of any game: a larger file is not one of these.
const MAX_RESULT_BYTES: u64 = 64 * 1024 * 1024;
/// Enough of the job ID to tell games and versions apart in a file name.
const JOB_TAG_CHARS: usize = 8;

/// One line of the game in the notebook. A line that is not `open` is there as context.
#[derive(Debug, Serialize)]
struct WorkLine<'a> {
    id: &'a str,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    speaker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    translation: Option<&'a str>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    open: bool,
}

#[derive(Debug, Serialize)]
struct Work<'a> {
    job_id: &'a str,
    game: &'a str,
    result_file: String,
    prompt: &'a str,
    glossary: Vec<BatchGlossaryEntry>,
    /// The lines of each game file in story order.
    files: Vec<Vec<WorkLine<'a>>>,
}

/// What the notebook gives back.
#[derive(Debug, Deserialize)]
pub(crate) struct ColabResult {
    format: String,
    version: u32,
    pub(crate) job_id: String,
    #[serde(default)]
    model: String,
    /// Translations by line ID, with the placeholder tokens still in them.
    translations: HashMap<String, String>,
    /// Why a line has no translation that passes the checks.
    #[serde(default)]
    problems: HashMap<String, String>,
}

/// The part of a file name that tells which job the file belongs to.
fn job_tag(job_id: &str) -> String {
    let id = job_id.strip_prefix("job_").unwrap_or(job_id);
    id.chars()
        .filter(char::is_ascii_alphanumeric)
        .take(JOB_TAG_CHARS)
        .collect()
}

fn result_file_stem(job_id: &str) -> String {
    format!("Kotone-{}-result", job_tag(job_id))
}

/// A name Windows accepts for the notebook of `game`.
pub(crate) fn notebook_file_name(game: &str, job_id: &str) -> String {
    let name = game
        .chars()
        .map(|ch| {
            if ch.is_control() || r#"<>:"/\|?*"#.contains(ch) {
                ' '
            } else {
                ch
            }
        })
        .collect::<String>();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.chars().take(60).collect::<String>();
    let name = name.trim_matches([' ', '.']);
    format!(
        "Kotone {}{}.ipynb",
        if name.is_empty() {
            String::new()
        } else {
            format!("{name} ")
        },
        job_tag(job_id)
    )
}

/// The notebook that translates `open` lines of the ledger's job.
pub(crate) fn notebook(
    ledger: &RunLedger<'_>,
    open: &[&Unit],
    job_id: &str,
    game: &str,
) -> Result<String, String> {
    let work = serde_json::to_vec(&work_for(ledger, open, job_id, game))
        .map_err(|error| format!("The lines could not be prepared: {error}"))?;
    let mut packer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    packer
        .write_all(&work)
        .map_err(|error| format!("The lines could not be packed: {error}"))?;
    let packed = packer
        .finish()
        .map_err(|error| format!("The lines could not be packed: {error}"))?;
    let script = SCRIPT.replacen(
        WORK_PLACEHOLDER,
        &base64::engine::general_purpose::STANDARD.encode(packed),
        1,
    );
    let guide = format!(
        "# แปลเกม {game} ด้วย Kotone\n\n\
         1. กด **เรียกใช้ทุกเซลล์ (Run all)** ที่แถบด้านบน\n\
         2. เปิดหน้านี้ค้างไว้จนแปลเสร็จ ไฟล์คำแปลจะดาวน์โหลดลงเครื่องเอง\n\
         3. กลับไปที่ Kotone\n\n\
         ถ้าต้องหยุดก่อน กดปุ่มหยุดด้านล่าง จะได้ไฟล์เฉพาะบรรทัดที่แปลแล้ว และกลับมาทำต่อได้"
    );
    let notebook = json!({
        "nbformat": 4,
        "nbformat_minor": 5,
        "metadata": {
            "accelerator": "GPU",
            "colab": { "gpuType": "T4", "provenance": [] },
            "kernelspec": { "name": "python3", "display_name": "Python 3" },
            "language_info": { "name": "python" },
        },
        "cells": [
            { "cell_type": "markdown", "id": "guide", "metadata": {}, "source": guide },
            {
                "cell_type": "code",
                "id": "translate",
                "metadata": { "cellView": "form" },
                "execution_count": null,
                "outputs": [],
                "source": script,
            },
        ],
    });
    serde_json::to_string(&notebook)
        .map_err(|error| format!("The notebook could not be written: {error}"))
}

fn work_for<'a>(
    ledger: &'a RunLedger<'_>,
    open: &[&Unit],
    job_id: &'a str,
    game: &'a str,
) -> Work<'a> {
    let units = &ledger.context.ordered_units;
    // Lines with the same text and speaker share one translation; the first open one is sent.
    let mut first_of_key = HashMap::new();
    let mut open_ids = HashSet::new();
    for unit in open {
        let index = ledger.context.order_index(unit);
        if let Some(&unit) = units.get(index) {
            first_of_key
                .entry(ledger.context.memory_key(unit))
                .or_insert_with(|| {
                    open_ids.insert(unit.unit_id.as_str());
                    unit.unit_id.as_str()
                });
        }
    }
    let mut files: Vec<(&str, Vec<WorkLine<'_>>)> = Vec::new();
    for (index, &unit) in units.iter().enumerate() {
        let is_open = open_ids.contains(unit.unit_id.as_str());
        let is_context = units[index..]
            .iter()
            .take(K4_CONTEXT_PREVIOUS_LINES + 1)
            .any(|next| {
                next.source_file == unit.source_file && open_ids.contains(next.unit_id.as_str())
            });
        if !is_context {
            continue;
        }
        let line = WorkLine {
            id: first_of_key
                .get(&ledger.context.memory_key(unit))
                .copied()
                .unwrap_or(&unit.unit_id),
            text: &unit.frozen_text,
            speaker: ledger.context.speaker_name(unit),
            translation: ledger
                .accepted
                .get(&unit.unit_id)
                .and_then(|result| result.validation.as_ref())
                .map(|validation| validation.translated_output.as_str()),
            open: is_open,
        };
        match files.last_mut() {
            Some((file, lines)) if *file == unit.source_file => lines.push(line),
            _ => files.push((&unit.source_file, vec![line])),
        }
    }
    Work {
        job_id,
        game,
        result_file: format!("{}.json", result_file_stem(job_id)),
        prompt: BATCH_TRANSLATION_PROMPT,
        glossary: ledger.context.glossary(&ledger.accepted),
        files: files.into_iter().map(|(_, lines)| lines).collect(),
    }
}

/// The result files of `job_id` in `folder`, newest first. A browser adds a number to the name of
/// a file it saves again.
pub(crate) fn result_files(folder: &Path, job_id: &str) -> Vec<PathBuf> {
    let stem = result_file_stem(job_id);
    let mut files = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.strip_prefix(&stem).is_some_and(|rest| {
                rest == ".json" || (rest.starts_with(" (") && rest.ends_with(").json"))
            })
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect::<Vec<_>>();
    files.sort_by(|left, right| right.0.cmp(&left.0));
    files.into_iter().map(|(_, path)| path).collect()
}

pub(crate) fn read_result(path: &Path) -> Result<ColabResult, String> {
    const WRONG_FILE: &str = "This is not a Kotone result file [COLAB_RESULT_INVALID]";
    let size = std::fs::metadata(path)
        .map_err(|error| {
            format!("The result file could not be read: {error} [COLAB_RESULT_UNREADABLE]")
        })?
        .len();
    if size > MAX_RESULT_BYTES {
        return Err(WRONG_FILE.to_string());
    }
    let text = std::fs::read_to_string(path).map_err(|error| {
        format!("The result file could not be read: {error} [COLAB_RESULT_UNREADABLE]")
    })?;
    let result = serde_json::from_str::<ColabResult>(&text).map_err(|_| WRONG_FILE.to_string())?;
    if result.format != RESULT_FORMAT || result.version != RESULT_VERSION {
        return Err(WRONG_FILE.to_string());
    }
    Ok(result)
}

/// What the result holds for the lines that are still open, checked like the answers of any other
/// AI. A line the notebook did not get to is left out, so it stays open.
pub(crate) fn outcomes<'a>(
    ledger: &RunLedger<'a>,
    open: &[&'a Unit],
    result: &ColabResult,
) -> Vec<(Vec<&'a Unit>, LineOutcome)> {
    // The notebook translated the first line of each text and speaker.
    let mut answer_by_key = HashMap::new();
    for &unit in &ledger.context.ordered_units {
        if let Some(text) = result.translations.get(&unit.unit_id) {
            answer_by_key.insert(ledger.context.memory_key(unit), Ok(text));
        } else if let Some(problem) = result.problems.get(&unit.unit_id) {
            answer_by_key.insert(ledger.context.memory_key(unit), Err(problem));
        }
    }
    let model_id = (!result.model.is_empty()).then(|| format!("{} (Colab)", result.model));
    open.iter()
        .filter_map(|&unit| {
            let text = match answer_by_key.get(&ledger.context.memory_key(unit))? {
                Ok(text) => {
                    let text = token_validation::without_added_markup(&unit.frozen_text, text);
                    token_validation::validate_frozen_model_output(&unit.frozen_text, &text)
                        .map(|()| text)
                        .map_err(|rejection| (rejection.code(), rejection.message().to_string()))
                }
                Err(problem) => Err(("colab_line_rejected", (*problem).clone())),
            };
            Some((
                vec![unit],
                LineOutcome {
                    text,
                    model_id: model_id.clone(),
                    prompt_version: Some(K4_PROMPT_VERSION),
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k4_static_pipeline_status_tests::{profile_request, temp_root, write_file};
    use crate::local_runtime_supervision_tests::test_app_state;
    use crate::{profiles, read_colab_result, write_colab_notebook, AppState, ColabImport};
    use serde_json::Value;
    use std::io::Read;
    use tokio_util::sync::CancellationToken;

    struct Game {
        state: AppState,
        profile: profiles::GameProfile,
        root: PathBuf,
        downloads: PathBuf,
    }

    impl Drop for Game {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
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
                &root.join(format!("game/data/Map{:03}.json", index + 1)),
                &json!({ "events": [null, { "pages": [{ "list": list }] }] }).to_string(),
            );
        }
        let state = test_app_state();
        let profile = state
            .cache
            .lock()
            .unwrap()
            .create_game_profile(profiles::CreateGameProfileRequest {
                engine: "rpg_maker".to_string(),
                ..profile_request(&root.join("game"))
            })
            .expect("create profile")
            .profile;
        Game {
            downloads: root.join("downloads"),
            state,
            profile,
            root,
        }
    }

    impl Game {
        /// Writes the notebook and returns the work its script would read.
        async fn export(&self) -> Result<Value, String> {
            let notebook = write_colab_notebook(
                &self.state,
                &self.profile,
                &self.downloads,
                &CancellationToken::new(),
            )
            .await?;
            let text = std::fs::read_to_string(&notebook.path).expect("notebook");
            let notebook: Value = serde_json::from_str(&text).expect("JSON notebook");
            assert_eq!(notebook["metadata"]["accelerator"], "GPU");
            let script = notebook["cells"][1]["source"].as_str().expect("script");
            assert!(!script.contains(WORK_PLACEHOLDER));
            let packed = script
                .split_once("\nWORK = \"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .expect("work")
                .0;
            let packed = base64::engine::general_purpose::STANDARD
                .decode(packed)
                .expect("base64");
            let mut work = String::new();
            flate2::read::GzDecoder::new(&packed[..])
                .read_to_string(&mut work)
                .expect("gzip");
            Ok(serde_json::from_str(&work).expect("JSON work"))
        }

        /// Saves a result file like the script does and imports it.
        async fn import(
            &self,
            work: &Value,
            translate: impl Fn(&Value) -> Result<String, &'static str>,
        ) -> Result<ColabImport, String> {
            let (mut translations, mut problems) = (json!({}), json!({}));
            for line in open_lines(work) {
                let id = line["id"].as_str().expect("id");
                match translate(line) {
                    Ok(text) => translations[id] = json!(text),
                    Err("") => {}
                    Err(problem) => problems[id] = json!(problem),
                }
            }
            let path = self
                .downloads
                .join(work["result_file"].as_str().expect("result file"));
            write_file(
                &path,
                &json!({ "format": RESULT_FORMAT, "version": 1, "job_id": work["job_id"], "model": "Test", "translations": translations, "problems": problems })
                    .to_string(),
            );
            read_colab_result(&self.state, &self.profile, &path, &CancellationToken::new()).await
        }
    }

    fn lines(work: &Value) -> Vec<&Value> {
        work["files"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|file| file.as_array().into_iter().flatten())
            .collect()
    }

    fn open_lines(work: &Value) -> Vec<&Value> {
        lines(work)
            .into_iter()
            .filter(|line| line["open"] == true)
            .collect()
    }

    fn texts(lines: Vec<&Value>) -> Vec<&str> {
        lines
            .into_iter()
            .map(|line| line["text"].as_str().unwrap_or_default())
            .collect()
    }

    #[tokio::test]
    async fn the_notebook_takes_the_open_lines_and_its_result_fills_every_equal_line() {
        let game = game(
            "colab_round_trip",
            &[
                &[
                    ("Mina", "Good evening."),
                    ("Ren", "........"),
                    ("Mina", "Good evening."),
                    ("Ren", "\\C[2]Who\\C[0] is there?"),
                ],
                &[("Mina", "Good evening."), ("Mina", "This one fails.")],
            ],
        );

        let work = game.export().await.expect("export");

        assert_eq!(
            open_lines(&work).len(),
            5,
            "both names, and each text of a speaker once: {work:#}"
        );
        assert_eq!(texts(open_lines(&work))[1], "Good evening.");
        let repeated = lines(&work)
            .into_iter()
            .filter(|line| line["text"] == "Good evening.")
            .collect::<Vec<_>>();
        assert_eq!(repeated.len(), 3, "the repeated ones stay as context");
        assert!(repeated
            .iter()
            .all(|line| line["id"] == repeated[0]["id"] && line["speaker"] == "Mina"));
        assert_eq!(work["glossary"].as_array().map(Vec::len), Some(2));

        let import = game
            .import(&work, |line| match line["text"].as_str() {
                Some("Mina") => Ok("มินา".to_string()),
                Some("This one fails.") => Err("The model gave no answer."),
                // The codes have to stay; the second import brings the line back with them.
                Some(text) if text.contains("KOTONE_TOKEN") => Ok("ใครอยู่ตรงนั้น".to_string()),
                Some("Ren") => Err(""),
                _ => Ok("สวัสดีตอนเย็น".to_string()),
            })
            .await
            .expect("import");

        assert_eq!(
            import,
            ColabImport {
                translated: 3 + 4,
                rejected: 2
            },
            "three greetings and four name boxes of Mina"
        );
        let rest = game.export().await.expect("second export");
        assert_eq!(
            texts(open_lines(&rest)).len(),
            3,
            "the rejected lines and the one the notebook did not get to: {rest:#}"
        );
        assert_eq!(
            rest["glossary"][0]["thai_name"], "มินา",
            "later lines spell the name the same way"
        );
        assert!(lines(&rest)
            .iter()
            .any(|line| line["translation"] == "สวัสดีตอนเย็น"));

        let import = game
            .import(&rest, |line| {
                let text = line["text"].as_str().expect("text");
                let tokens = text
                    .split_whitespace()
                    .flat_map(|word| {
                        word.match_indices("KOTONE_TOKEN_")
                            .map(move |(at, _)| &word[at..at + 34])
                    })
                    .collect::<Vec<_>>();
                Ok(match tokens[..] {
                    [first, second] => format!("{first}ใคร{second}อยู่ตรงนั้น"),
                    _ => "คำแปลไทย".to_string(),
                })
            })
            .await
            .expect("second import");
        assert_eq!(import.rejected, 0);
        assert_eq!(
            game.export().await.err().as_deref(),
            Some("Every line of the game is translated already [COLAB_NOTHING_OPEN]")
        );
    }

    #[tokio::test]
    async fn a_file_of_another_game_or_another_kind_is_refused() {
        let first = game("colab_first", &[&[("", "Hello there.")]]);
        let second = game("colab_second", &[&[("", "Good night.")]]);
        let work = first.export().await.expect("export");
        let other = second.import(&work, |_| Ok("สวัสดี".to_string())).await;
        let path = first.downloads.join("notes.json");
        write_file(&path, "{\"format\":\"something else\"}");
        let wrong = read_result(&path).map(|_| ());

        assert!(
            other
                .as_ref()
                .is_err_and(|error| error.contains("[COLAB_RESULT_OTHER_GAME]")),
            "{other:?}"
        );
        assert!(
            wrong
                .as_ref()
                .is_err_and(|error| error.contains("[COLAB_RESULT_INVALID]")),
            "{wrong:?}"
        );
    }

    #[test]
    fn result_files_are_found_by_their_job_also_when_the_browser_numbered_them() {
        let folder = temp_root("colab_downloads");
        let job = "job_0123456789abcdef";
        for name in [
            "Kotone-01234567-result.json",
            "Kotone-01234567-result (1).json",
            "Kotone-01234567-result.json.crdownload",
            "Kotone-89abcdef-result.json",
            "Kotone My Game 01234567.ipynb",
        ] {
            write_file(&folder.join(name), "{}");
        }

        let mut found = result_files(&folder, job)
            .iter()
            .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
            .collect::<Vec<_>>();
        found.sort();
        let _ = std::fs::remove_dir_all(&folder);

        assert_eq!(
            found,
            [
                "Kotone-01234567-result (1).json",
                "Kotone-01234567-result.json"
            ]
        );
        assert_eq!(
            notebook_file_name("A: \"Night\" / Part 2?", job),
            "Kotone A Night Part 2 01234567.ipynb"
        );
        assert_eq!(notebook_file_name("...", job), "Kotone 01234567.ipynb");
    }
}
