//! One-press install, update and removal of a finished translation. The run is owned by
//! the backend: it continues when the Control Center window is destroyed, reports each
//! step as an event, and keeps its result so a reopened window can show what happened.

use crate::translation_job::{
    self, TranslationJob, TranslationJobBlocker, TranslationJobState,
    TranslationJobStaticPatchOperation as Operation,
    TranslationJobStaticPatchOperationResult as OperationResult,
    TranslationJobStaticPatchOperationStatus as OperationStatus,
    TranslationJobUnitTranslationResult,
};
use crate::{profiles, AppState};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tauri::{Emitter, Manager};

pub const INSTALL_PROGRESS_EVENT: &str = "k4-translation-install-progress";
pub const INSTALL_FINISHED_EVENT: &str = "k4-translation-install-finished";

/// Blocker codes meaning the game's files changed since the translation was made.
const GAME_FILES_CHANGED_BLOCKERS: [&str; 3] = [
    "source_fingerprint_changed",
    "readiness_report_changed",
    "stale_source_changed",
];
/// Blocker codes of an Apply or Remove that changed some game files and stopped.
const PARTLY_CHANGED_BLOCKERS: [&str; 2] = [
    translation_job::APPLY_FAILED_NOT_RESTORED_BLOCKER,
    translation_job::REMOVE_FAILED_PARTWAY_BLOCKER,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallMode {
    Install,
    Update,
    Uninstall,
}

impl InstallMode {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "install" => Some(Self::Install),
            "update" => Some(Self::Update),
            "uninstall" => Some(Self::Uninstall),
            _ => None,
        }
    }

    fn steps(self) -> &'static [InstallStep] {
        match self {
            Self::Install => &[
                InstallStep::Build,
                InstallStep::DryRun,
                InstallStep::Apply,
                InstallStep::Verify,
            ],
            Self::Update => &[
                InstallStep::Remove,
                InstallStep::Build,
                InstallStep::DryRun,
                InstallStep::Apply,
                InstallStep::Verify,
            ],
            Self::Uninstall => &[InstallStep::Remove],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallStep {
    Remove,
    Build,
    DryRun,
    Apply,
    Verify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Running,
    Done,
    Skipped,
    Failed,
}

/// Stable result codes; the Control Center maps each one to plain text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InstallCode {
    InstallDone,
    RemoveDone,
    NotTranslatedYet,
    TranslationRunning,
    AnotherInstallRunning,
    GameFolderMissing,
    GameMarkerUnreadable,
    OlderTranslationInstalled,
    NotInstalled,
    GameFilesChanged,
    BuildFailed,
    CheckFailed,
    ApplyFailedRestored,
    ApplyFailedIncomplete,
    VerifyFailed,
    RemoveFailed,
    /// The saved original of a translated file is lost; the rest was put back.
    OriginalsLost,
}

impl InstallCode {
    fn succeeded(self) -> bool {
        matches!(self, Self::InstallDone | Self::RemoveDone)
    }
}

/// What the game folder holds when the run ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GameFolderState {
    /// The run did not change the game folder.
    Unchanged,
    /// No Kotone translation file is in the game folder.
    Original,
    /// Every translation file is in the game folder.
    Translated,
    /// Some game files are translated and others are original.
    Mixed,
    /// The run stopped in a way that leaves the game folder's state unknown.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallResult {
    pub profile_id: String,
    pub mode: InstallMode,
    pub code: InstallCode,
    pub succeeded: bool,
    pub game_folder: GameFolderState,
    pub failed_step: Option<InstallStep>,
    pub job_id: Option<String>,
    /// Technical detail (blocker codes and reasons, or the error); not meant for users.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallProgressEvent {
    pub profile_id: String,
    pub mode: InstallMode,
    pub step: InstallStep,
    pub status: StepStatus,
    /// The result code when `status` is failed.
    pub code: Option<InstallCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ActiveInstall {
    pub profile_id: String,
    pub game_name: String,
    pub mode: InstallMode,
    pub step: Option<InstallStep>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InstallStatus {
    /// The install, update or removal running now, for any game.
    pub active: Option<ActiveInstall>,
    /// The latest finished run of the asked game since Kotone started.
    pub last_result: Option<InstallResult>,
}

#[derive(Default)]
pub struct InstallRegistryState {
    active: Option<ActiveInstall>,
    /// Games whose files a developer patch step is changing now.
    developer_steps: HashSet<String>,
    last_results: HashMap<String, InstallResult>,
}

impl InstallRegistryState {
    /// True while an install or a developer patch step changes this game's files.
    pub fn running_for(&self, profile_id: &str) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| active.profile_id == profile_id)
            || self.developer_steps.contains(profile_id)
    }

    pub fn forget(&mut self, profile_id: &str) {
        self.last_results.remove(profile_id);
    }
}

/// The one install, update or removal that may run at a time, and the latest result of
/// each game. Install starts, developer patch steps, translation starts, relinks and game
/// deletion take this lock first, so none of them can slip past another's check.
#[derive(Default)]
pub struct InstallRegistry {
    state: Mutex<InstallRegistryState>,
}

impl InstallRegistry {
    pub fn lock(&self) -> MutexGuard<'_, InstallRegistryState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn running_for(&self, profile_id: &str) -> bool {
        self.lock().running_for(profile_id)
    }

    pub fn any_running(&self) -> bool {
        let registry = self.lock();
        registry.active.is_some() || !registry.developer_steps.is_empty()
    }

    pub fn status(&self, profile_id: Option<&str>) -> InstallStatus {
        let registry = self.lock();
        InstallStatus {
            active: registry.active.clone(),
            last_result: profile_id.and_then(|id| registry.last_results.get(id).cloned()),
        }
    }

    /// Claims `profile_id` for one developer patch step, or None while its files are changing.
    pub fn claim_developer_step(&self, profile_id: &str) -> Option<DeveloperStepClaim<'_>> {
        let mut registry = self.lock();
        if registry.running_for(profile_id) {
            return None;
        }
        registry.developer_steps.insert(profile_id.to_string());
        Some(DeveloperStepClaim {
            registry: self,
            profile_id: profile_id.to_string(),
        })
    }
}

/// A developer patch step's hold on its game: no install of that game starts until it is
/// dropped.
pub struct DeveloperStepClaim<'a> {
    registry: &'a InstallRegistry,
    profile_id: String,
}

impl Drop for DeveloperStepClaim<'_> {
    fn drop(&mut self) {
        self.registry
            .lock()
            .developer_steps
            .remove(&self.profile_id);
    }
}

/// The claim on the one install slot. Dropping it without `finish` frees the slot, so a
/// failed worker never leaves the slot taken.
pub struct InstallClaim<'a> {
    registry: &'a InstallRegistry,
    profile_id: String,
    finished: bool,
}

impl InstallClaim<'_> {
    fn set_step(&self, step: InstallStep) {
        let mut registry = self.registry.lock();
        if let Some(active) = registry
            .active
            .as_mut()
            .filter(|active| active.profile_id == self.profile_id)
        {
            active.step = Some(step);
        }
    }

    fn finish(mut self, result: &InstallResult) {
        let mut registry = self.registry.lock();
        registry.active = None;
        registry
            .last_results
            .insert(self.profile_id.clone(), result.clone());
        self.finished = true;
    }
}

impl Drop for InstallClaim<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.registry.lock().active = None;
        }
    }
}

/// What one run will do, decided before any step runs.
pub struct InstallPlan {
    profile: profiles::GameProfile,
    mode: InstallMode,
    target_language: String,
    /// True when the run first takes out the patch recorded in the game folder.
    remove: bool,
    /// The finished job that is installed; None for a removal.
    job: Option<TranslationJob>,
    /// The installed job, or for a removal the job its patch was made from.
    job_id: String,
    /// False when this job's patch is already in the game folder: building would scan
    /// its patched files as the source.
    build: bool,
}

pub enum Begun<'a> {
    Refused(InstallResult),
    Started(Box<InstallPlan>, InstallClaim<'a>),
}

/// What one step did, reduced to what decides the next step and the result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepOutcome {
    Passed,
    /// Nothing in the game folder changed, or every change was put back.
    Refused {
        blocker_codes: Vec<String>,
        detail: String,
    },
    /// The game files changed as intended, but the game-folder record of it could not
    /// be written.
    NotRecorded {
        detail: String,
    },
    /// Some game files changed, and the step could neither finish nor put them back.
    PartlyChanged {
        detail: String,
    },
    /// Failed in a way that may have changed the game files.
    Failed {
        detail: String,
    },
    /// Remove put back every file except those whose saved original is lost.
    OriginalsLost {
        detail: String,
    },
}

pub trait InstallSteps {
    fn run(&mut self, step: InstallStep) -> StepOutcome;
}

fn install_result(
    profile_id: &str,
    mode: InstallMode,
    code: InstallCode,
    game_folder: GameFolderState,
) -> InstallResult {
    InstallResult {
        profile_id: profile_id.to_string(),
        mode,
        code,
        succeeded: code.succeeded(),
        game_folder,
        failed_step: None,
        job_id: None,
        detail: None,
    }
}

fn refused(
    profile_id: &str,
    mode: InstallMode,
    code: InstallCode,
    detail: String,
) -> Result<Begun<'static>, String> {
    Ok(Begun::Refused(InstallResult {
        detail: Some(detail),
        ..install_result(profile_id, mode, code, GameFolderState::Unchanged)
    }))
}

/// Checks whether the run may start and claims the install slot when it may. Refusals
/// change nothing and are not stored as the game's latest result.
pub fn begin_install<'a>(
    state: &'a AppState,
    local_data_dir: &Path,
    profile_id: &str,
    mode: InstallMode,
    target_language: &str,
) -> Result<Begun<'a>, String> {
    let profile_id = crate::required_profile_id(profile_id)?;
    let mut registry = state.translation_installs.lock();
    let profile = {
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        cache
            .get_game_profile(&profile_id)
            .map_err(crate::profile_error)?
            .ok_or_else(|| crate::profile_error(profiles::ProfileError::NotFound))?
    };
    if let Some(active) = &registry.active {
        return refused(
            &profile_id,
            mode,
            InstallCode::AnotherInstallRunning,
            format!(
                "Kotone is already changing the files of {}.",
                active.game_name
            ),
        );
    }
    if registry.running_for(&profile_id) {
        return refused(
            &profile_id,
            mode,
            InstallCode::AnotherInstallRunning,
            "A developer patch step is changing this game's files.".to_string(),
        );
    }
    let translating = state
        .k4_generation_requests
        .lock()
        .map_or(true, |runs| runs.contains_key(&profile_id));
    if translating {
        return refused(
            &profile_id,
            mode,
            InstallCode::TranslationRunning,
            "This game is being translated.".to_string(),
        );
    }
    let game_root = Path::new(&profile.canonical_installation_path);
    if profile.installation_status != profiles::InstallationStatus::Available || !game_root.is_dir()
    {
        return refused(
            &profile_id,
            mode,
            InstallCode::GameFolderMissing,
            format!("The game folder {} cannot be found.", game_root.display()),
        );
    }
    let marker = match translation_job::read_static_patch_game_marker(game_root) {
        Ok(marker) => marker,
        Err(error) => {
            return refused(
                &profile_id,
                mode,
                InstallCode::GameMarkerUnreadable,
                crate::translation_job_error(error),
            )
        }
    };
    // The folder's own record decides, whichever saved game wrote it: the game may have been
    // moved, copied or added again since.
    let applied = marker.filter(translation_job::static_patch_marker_holds_applied_patch);

    let plan = if mode == InstallMode::Uninstall {
        let Some(applied) = applied else {
            return refused(
                &profile_id,
                mode,
                InstallCode::NotInstalled,
                "No Kotone translation is installed in this game.".to_string(),
            );
        };
        InstallPlan {
            profile,
            mode,
            target_language: target_language.to_string(),
            remove: true,
            job: None,
            job_id: applied.job_id,
            build: false,
        }
    } else {
        // A game updated or reinstalled over the translated files holds nothing to remove.
        let applied = applied.filter(|marker| {
            translation_job::static_patch_marker_files_remain(game_root, marker).unwrap_or(true)
        });
        let cache = state.cache.lock().map_err(|e| e.to_string())?;
        let Some(job) = cache
            .list_translation_jobs(Some(&profile_id))
            .map_err(crate::translation_job_error)?
            .into_iter()
            .next()
        else {
            return refused(
                &profile_id,
                mode,
                InstallCode::NotTranslatedYet,
                "This game has not been translated.".to_string(),
            );
        };
        if job.job_state == TranslationJobState::StaleSourceChanged {
            return refused(
                &profile_id,
                mode,
                InstallCode::GameFilesChanged,
                "The game's files changed after it was translated.".to_string(),
            );
        }
        // Refused before any step, so an update never removes the installed patch
        // for a translation whose patch cannot be built.
        if job.job_state != TranslationJobState::ReadyForTranslation {
            return refused(
                &profile_id,
                mode,
                InstallCode::BuildFailed,
                format!(
                    "The translation cannot be built while its state is {:?}.",
                    job.job_state
                ),
            );
        }
        // Every line has to have been tried. One that kept failing its check does not hold
        // the rest back: the game shows that line in its own language.
        let tried = cache
            .list_translation_job_unit_results(&job.job_id)
            .map_err(crate::translation_job_error)?
            .len();
        let accepted = crate::k4_accepted_unit_results(&cache, &job)?;
        let total = job.frozen_units.len();
        if tried < total || accepted.is_empty() {
            return refused(
                &profile_id,
                mode,
                InstallCode::NotTranslatedYet,
                format!("{} of {total} lines are translated.", accepted.len()),
            );
        }
        let same_job_applied = applied
            .as_ref()
            .is_some_and(|applied| applied.job_id == job.job_id);
        if mode == InstallMode::Install && applied.is_some() && !same_job_applied {
            return refused(
                &profile_id,
                mode,
                InstallCode::OlderTranslationInstalled,
                "An earlier translation of this game is installed.".to_string(),
            );
        }
        // Installing again only finishes or re-checks the patch in the game; a patch
        // built before later lines or corrections is replaced by Update.
        if mode == InstallMode::Install
            && same_job_applied
            && installed_patch_outdated(local_data_dir, &job, &accepted)?
        {
            return refused(
                &profile_id,
                mode,
                InstallCode::OlderTranslationInstalled,
                "The installed translation does not include the latest translated or corrected lines.".to_string(),
            );
        }
        let (remove, build) = match mode {
            InstallMode::Update => (applied.is_some(), true),
            _ => (false, !same_job_applied),
        };
        InstallPlan {
            profile,
            mode,
            target_language: target_language.to_string(),
            remove,
            job_id: job.job_id.clone(),
            job: Some(job),
            build,
        }
    };

    registry.active = Some(ActiveInstall {
        profile_id: profile_id.clone(),
        game_name: crate::k4_game_display_name(&plan.profile),
        mode,
        step: None,
    });
    Ok(Begun::Started(
        Box::new(plan),
        InstallClaim {
            registry: &state.translation_installs,
            profile_id,
            finished: false,
        },
    ))
}

/// True when the staged patch of `job` was built from other lines than its saved accepted
/// ones, for example before a correction. A missing or unreadable manifest is left to the
/// dry run, which reports it.
fn installed_patch_outdated(
    local_data_dir: &Path,
    job: &TranslationJob,
    accepted: &[TranslationJobUnitTranslationResult],
) -> Result<bool, String> {
    let artifact_root = crate::k4_static_patch_artifact_root(local_data_dir, &job.job_id)?;
    let manifest_path = translation_job::static_artifact_manifest_path(&artifact_root);
    Ok(
        translation_job::read_static_artifact_manifest(&manifest_path).is_ok_and(|manifest| {
            !crate::k4_artifact_matches_results(
                &manifest,
                &translation_job::accepted_results_fingerprint(accepted),
            )
        }),
    )
}

/// The result code and game folder state when `outcome` ends the run, or None when the
/// run goes on to the next step.
fn step_verdict(
    mode: InstallMode,
    step: InstallStep,
    outcome: &StepOutcome,
    removed: bool,
) -> Option<(InstallCode, GameFolderState)> {
    use GameFolderState as Folder;
    use InstallCode as Code;
    let before_writing = if removed {
        Folder::Original
    } else {
        Folder::Unchanged
    };
    let files_changed = |codes: &[String]| {
        codes
            .iter()
            .any(|code| GAME_FILES_CHANGED_BLOCKERS.contains(&code.as_str()))
    };
    match (step, outcome) {
        (InstallStep::Remove, StepOutcome::Passed) if mode == InstallMode::Uninstall => {
            Some((Code::RemoveDone, Folder::Original))
        }
        (InstallStep::Verify, StepOutcome::Passed) => Some((Code::InstallDone, Folder::Translated)),
        (_, StepOutcome::Passed) => None,
        (InstallStep::Remove, StepOutcome::Refused { blocker_codes, .. })
            if files_changed(blocker_codes) =>
        {
            Some((Code::GameFilesChanged, Folder::Unchanged))
        }
        (InstallStep::Remove, StepOutcome::Refused { .. }) => {
            Some((Code::RemoveFailed, Folder::Unchanged))
        }
        (InstallStep::Remove, StepOutcome::OriginalsLost { .. }) => {
            Some((Code::OriginalsLost, Folder::Mixed))
        }
        (InstallStep::Remove, StepOutcome::NotRecorded { .. }) => {
            Some((Code::RemoveFailed, Folder::Original))
        }
        (InstallStep::Remove, _) => Some((Code::RemoveFailed, Folder::Unknown)),
        (InstallStep::Build, StepOutcome::Refused { blocker_codes, .. })
            if files_changed(blocker_codes) =>
        {
            Some((Code::GameFilesChanged, before_writing))
        }
        (InstallStep::Build, _) => Some((Code::BuildFailed, before_writing)),
        (InstallStep::DryRun, StepOutcome::Refused { blocker_codes, .. })
            if files_changed(blocker_codes) =>
        {
            Some((Code::GameFilesChanged, before_writing))
        }
        (InstallStep::DryRun, _) => Some((Code::CheckFailed, before_writing)),
        (InstallStep::Apply, StepOutcome::Refused { .. }) => {
            Some((Code::ApplyFailedRestored, before_writing))
        }
        (InstallStep::Apply, StepOutcome::PartlyChanged { .. }) => {
            Some((Code::ApplyFailedIncomplete, Folder::Mixed))
        }
        // Apply records its patch before it writes, so it never reports written files that
        // are not recorded; any other failure leaves the folder unknown.
        (InstallStep::Apply, _) => Some((Code::ApplyFailedIncomplete, Folder::Unknown)),
        (InstallStep::Verify, StepOutcome::NotRecorded { .. }) => {
            Some((Code::VerifyFailed, Folder::Translated))
        }
        (InstallStep::Verify, _) => Some((Code::VerifyFailed, Folder::Unknown)),
    }
}

fn outcome_detail(outcome: &StepOutcome) -> Option<String> {
    match outcome {
        StepOutcome::Passed => None,
        StepOutcome::Refused { detail, .. }
        | StepOutcome::NotRecorded { detail }
        | StepOutcome::PartlyChanged { detail }
        | StepOutcome::Failed { detail }
        | StepOutcome::OriginalsLost { detail } => Some(detail.clone()),
    }
}

/// Runs the plan's steps in order and stops at the first one that does not pass. Every
/// mode ends with Verify or, for a removal, Remove, and only a pass of that step is
/// reported as success. The result is stored as the game's latest result.
pub fn run_install_steps(
    plan: &InstallPlan,
    claim: InstallClaim<'_>,
    steps: &mut dyn InstallSteps,
    notify: &mut dyn FnMut(InstallProgressEvent),
) -> InstallResult {
    let profile_id = plan.profile.profile_id.clone();
    let mut report = |step: InstallStep, status: StepStatus, code: Option<InstallCode>| {
        notify(InstallProgressEvent {
            profile_id: profile_id.clone(),
            mode: plan.mode,
            step,
            status,
            code,
        })
    };
    let mut removed = false;
    for &step in plan.mode.steps() {
        let skipped = match step {
            InstallStep::Remove => !plan.remove,
            InstallStep::Build => !plan.build,
            _ => false,
        };
        if skipped {
            report(step, StepStatus::Skipped, None);
            continue;
        }
        claim.set_step(step);
        report(step, StepStatus::Running, None);
        let outcome = steps.run(step);
        let Some((code, game_folder)) = step_verdict(plan.mode, step, &outcome, removed) else {
            report(step, StepStatus::Done, None);
            removed |= step == InstallStep::Remove;
            continue;
        };
        let succeeded = code.succeeded();
        report(
            step,
            if succeeded {
                StepStatus::Done
            } else {
                StepStatus::Failed
            },
            (!succeeded).then_some(code),
        );
        let result = InstallResult {
            failed_step: (!succeeded).then_some(step),
            job_id: Some(plan.job_id.clone()),
            detail: outcome_detail(&outcome),
            ..install_result(&profile_id, plan.mode, code, game_folder)
        };
        claim.finish(&result);
        return result;
    }
    unreachable!("the last step of every install mode ends the run")
}

fn blockers_detail(blockers: &[TranslationJobBlocker]) -> String {
    blockers
        .iter()
        .map(|blocker| format!("{}: {}", blocker.code, blocker.reason))
        .collect::<Vec<_>>()
        .join("; ")
}

fn refused_by(blockers: &[TranslationJobBlocker]) -> StepOutcome {
    StepOutcome::Refused {
        blocker_codes: blockers
            .iter()
            .map(|blocker| blocker.code.clone())
            .collect(),
        detail: blockers_detail(blockers),
    }
}

fn refused_before_change(detail: &str) -> StepOutcome {
    StepOutcome::Refused {
        blocker_codes: Vec::new(),
        detail: detail.to_string(),
    }
}

/// Reduces a patch operation's result.
fn operation_outcome(operation: Operation, result: Result<OperationResult, String>) -> StepOutcome {
    match result {
        Ok(result) => patch_outcome(operation, result.status, &result.blockers),
        // A dry-run never writes, and Apply reports a failed write as a result, so their
        // errors come before any game file changes.
        Err(detail) if operation != Operation::Verify => refused_before_change(&detail),
        Err(detail) => StepOutcome::Failed { detail },
    }
}

fn patch_outcome(
    operation: Operation,
    status: OperationStatus,
    blockers: &[TranslationJobBlocker],
) -> StepOutcome {
    let finished_status = match operation {
        Operation::DryRun => OperationStatus::Ready,
        Operation::Apply => OperationStatus::Applied,
        Operation::Verify => OperationStatus::Verified,
        Operation::Remove => OperationStatus::Removed,
    };
    let detail = blockers_detail(blockers);
    let has_blocker = |codes: &[&str]| {
        blockers
            .iter()
            .any(|blocker| codes.contains(&blocker.code.as_str()))
    };
    if status == finished_status {
        if blockers.is_empty() {
            StepOutcome::Passed
        } else {
            StepOutcome::NotRecorded { detail }
        }
    } else if has_blocker(&PARTLY_CHANGED_BLOCKERS) {
        StepOutcome::PartlyChanged { detail }
    } else if has_blocker(&[translation_job::REMOVE_BACKUP_MISSING_BLOCKER]) {
        StepOutcome::OriginalsLost { detail }
    } else {
        refused_by(blockers)
    }
}

/// The steps run against the game folder and Kotone's records.
pub struct GameInstallSteps<'a> {
    pub state: &'a AppState,
    pub local_data_dir: &'a Path,
    pub plan: &'a InstallPlan,
}

impl GameInstallSteps<'_> {
    fn report(&self) -> Result<crate::source_capability::TranslationReadinessReport, String> {
        crate::scan_k4_static_patch_report(&self.plan.profile, &self.plan.target_language)
    }

    /// Takes the patch out of the game folder from the record in that folder. Before an update
    /// it first makes sure that the new translation fits the game: otherwise the player would
    /// lose the installed one and get nothing for it.
    fn remove(&self) -> StepOutcome {
        let game_root = Path::new(&self.plan.profile.canonical_installation_path);
        let marker = match translation_job::read_static_patch_game_marker(game_root) {
            Ok(Some(marker)) => marker,
            Ok(None) => return refused_before_change("The game folder has no Kotone record."),
            Err(error) => return refused_before_change(&crate::translation_job_error(error)),
        };
        if let Some(job) = &self.plan.job {
            let matches = self.report().and_then(|report| {
                translation_job::job_fits_game_without_patch(job, &marker, &report)
                    .map_err(crate::translation_job_error)
            });
            match matches {
                Ok(true) => {}
                Ok(false) => return self.sources_changed(job),
                Err(detail) => return refused_before_change(&detail),
            }
        }
        match translation_job::remove_static_patch_recorded_by(game_root, &marker) {
            Ok(removal) => patch_outcome(Operation::Remove, removal.status, &removal.blockers),
            Err(error) => refused_before_change(&crate::translation_job_error(error)),
        }
    }

    /// Records that the game's files changed, so the Library offers to translate what is new.
    fn sources_changed(&self, job: &TranslationJob) -> StepOutcome {
        let blockers = [translation_job::static_patch_blocker(
            "source_fingerprint_changed",
            "The game's files changed after it was translated.",
        )];
        self.mark_sources_changed(job, &blockers);
        refused_by(&blockers)
    }

    fn mark_sources_changed(&self, job: &TranslationJob, blockers: &[TranslationJobBlocker]) {
        let marked = self
            .state
            .cache
            .lock()
            .map_err(|e| e.to_string())
            .and_then(|cache| {
                cache
                    .mark_translation_job_source_changed(&job.job_id, blockers)
                    .map_err(crate::translation_job_error)
            });
        if let Err(error) = marked {
            eprintln!("[Kotone][Install] the changed game could not be recorded: {error}");
        }
    }

    fn patch_operation(&self, job: &TranslationJob, operation: Operation) -> StepOutcome {
        let report = match self.report() {
            Ok(report) => report,
            Err(detail) => return refused_before_change(&detail),
        };
        let result = crate::run_static_patch_operation_for_report(
            &self.state.cache,
            self.local_data_dir,
            &self.plan.profile,
            job,
            &report,
            operation,
            &self.plan.target_language,
        );
        let outcome = operation_outcome(operation, result);
        if let StepOutcome::Refused { blocker_codes, .. } = &outcome {
            if operation != Operation::Verify
                && blocker_codes
                    .iter()
                    .any(|code| GAME_FILES_CHANGED_BLOCKERS.contains(&code.as_str()))
            {
                return self.sources_changed(job);
            }
        }
        outcome
    }

    /// Builds the patch from the saved translated lines; the AI is not needed.
    fn build(&self, job: &TranslationJob) -> StepOutcome {
        let built = self.report().and_then(|report| {
            crate::build_static_patch_artifact_for_report(
                &self.state.cache,
                self.local_data_dir,
                job,
                &report,
                &self.plan.target_language,
            )
        });
        match built {
            Ok(result) if result.can_build && result.artifact.is_some() => StepOutcome::Passed,
            Ok(result) => refused_by(&result.blockers),
            Err(detail) => StepOutcome::Failed { detail },
        }
    }
}

impl InstallSteps for GameInstallSteps<'_> {
    fn run(&mut self, step: InstallStep) -> StepOutcome {
        match (step, &self.plan.job) {
            (InstallStep::Remove, _) => self.remove(),
            (_, None) => refused_before_change("A removal has no translation to install."),
            (InstallStep::Build, Some(job)) => self.build(job),
            (InstallStep::DryRun, Some(job)) => self.patch_operation(job, Operation::DryRun),
            (InstallStep::Apply, Some(job)) => self.patch_operation(job, Operation::Apply),
            (InstallStep::Verify, Some(job)) => self.patch_operation(job, Operation::Verify),
        }
    }
}

/// Installs (`mode` "install"), updates ("update") or removes ("uninstall") the game's
/// finished translation, stopping at the first step that fails. Emits
/// `k4-translation-install-progress` for each step and `k4-translation-install-finished`
/// with the result of a run that started; a refusal is only returned.
#[tauri::command]
pub async fn run_k4_translation_install(
    app: tauri::AppHandle,
    profile_id: String,
    mode: String,
    target_language: Option<String>,
) -> Result<InstallResult, String> {
    let mode = InstallMode::parse(mode.trim()).ok_or_else(|| {
        "Translation install mode must be install, update or uninstall [K4_INSTALL_MODE_INVALID]"
            .to_string()
    })?;
    let target_language = crate::normalize_k4_target_language(target_language)?;
    let local_data_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    // A blocking task keeps running when the window that asked for it is destroyed.
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (plan, claim) =
            match begin_install(&state, &local_data_dir, &profile_id, mode, &target_language)? {
                Begun::Refused(result) => return Ok(result),
                Begun::Started(plan, claim) => (plan, claim),
            };
        let mut steps = GameInstallSteps {
            state: &state,
            local_data_dir: &local_data_dir,
            plan: &plan,
        };
        let result = run_install_steps(&plan, claim, &mut steps, &mut |event| {
            if let Err(error) = app.emit(INSTALL_PROGRESS_EVENT, event) {
                eprintln!("[Kotone][Install] progress emit failed: {error}");
            }
        });
        if let Err(error) = app.emit(INSTALL_FINISHED_EVENT, &result) {
            eprintln!("[Kotone][Install] result emit failed: {error}");
        }
        Ok(result)
    })
    .await
    .map_err(|_| "Translation install worker failed [K4_INSTALL_WORKER]".to_string())?
}

/// The install running now (any game) and the latest finished result of `profile_id`.
#[tauri::command]
pub fn get_k4_translation_install_status(
    state: tauri::State<'_, AppState>,
    profile_id: Option<String>,
) -> InstallStatus {
    state
        .translation_installs
        .status(profile_id.as_deref().map(str::trim))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::k4_static_pipeline_status_tests::{
        accepted_results_for_job, create_ready_job, profile_request, temp_root, write_file,
    };
    use crate::local_runtime_supervision_tests::test_app_state;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::mpsc;

    const RENPY: &str = "renpy";
    const RPG_MAKER: &str = "RPG Maker";
    const TYRANO_SCRIPT: &str = "TyranoScript";
    const RENPY_SCRIPT: &str = "label start:\n    \"Hello there.\"\n    e \"Speaker line.\"\n";
    const RPG_MAKER_MAP: &str = r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Hello there."]},{"code":401,"parameters":["Please talk to the angel on the left."]}]}]}]}"#;
    const RPG_MAKER_SECOND_MAP: &str =
        r#"{"events":[null,{"pages":[{"list":[{"code":401,"parameters":["Good night."]}]}]}]}"#;
    const MAP_001: &str = "www/data/Map001.json";
    const MAP_002: &str = "www/data/Map002.json";
    const TYRANO_SCENARIO: &str = "*start\n#Mina\nHello there.[p]\nGood night.[p]\n";
    const GAME_MARKER_DIR: &str = ".kotone";
    const FIXTURE_TRANSLATION: &str = "ข้อความแปลภาษาไทย";
    const CORRECTED_TRANSLATION: &str = "สวัสดีครับ";

    /// One fixture game folder and its saved profile in a fresh app state.
    struct Game {
        state: AppState,
        root: PathBuf,
        data: PathBuf,
        profile_id: String,
        job: TranslationJob,
    }

    impl Drop for Game {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
            let _ = fs::remove_dir_all(&self.data);
        }
    }

    fn write_game_files(root: &Path, engine: &str) {
        match engine {
            RPG_MAKER => write_file(&root.join("www/data/Map001.json"), RPG_MAKER_MAP),
            TYRANO_SCRIPT => write_file(&root.join("data/scenario/scene1.ks"), TYRANO_SCENARIO),
            _ => write_file(&root.join("game/script.rpy"), RENPY_SCRIPT),
        }
    }

    /// Saves a profile for `root` with a ready job; every line is translated when
    /// `translated` is true.
    fn add_game(
        state: &AppState,
        root: &Path,
        engine: &str,
        translated: bool,
    ) -> (String, TranslationJob) {
        write_game_files(root, engine);
        let cache = state.cache.lock().expect("cache");
        let profile = cache
            .create_game_profile(profiles::CreateGameProfileRequest {
                engine: engine.to_string(),
                ..profile_request(root)
            })
            .expect("create profile")
            .profile;
        let (job, _report) = create_ready_job(&cache, &profile);
        if translated {
            cache
                .upsert_translation_job_unit_results(&job.job_id, &accepted_results_for_job(&job))
                .expect("save translated lines");
        }
        (profile.profile_id, job)
    }

    fn game(name: &str, engine: &str, translated: bool) -> Game {
        let state = test_app_state();
        let root = temp_root(name);
        let data = temp_root(&format!("{name}_app_data"));
        let (profile_id, job) = add_game(&state, &root, engine, translated);
        Game {
            state,
            root,
            data,
            profile_id,
            job,
        }
    }

    /// A translated RPG Maker game whose patch replaces two files.
    fn rpg_maker_game_with_two_maps(name: &str) -> Game {
        let state = test_app_state();
        let root = temp_root(name);
        write_file(&root.join(MAP_002), RPG_MAKER_SECOND_MAP);
        let (profile_id, job) = add_game(&state, &root, RPG_MAKER, true);
        Game {
            state,
            data: temp_root(&format!("{name}_app_data")),
            root,
            profile_id,
            job,
        }
    }

    fn test_run(profile_id: &str) -> crate::K4GenerationRun {
        crate::K4GenerationRun {
            run_id: 1,
            cancel_token: tokio_util::sync::CancellationToken::new(),
            profile_id: profile_id.to_string(),
            job_id: String::new(),
            game_name: "Test Game".to_string(),
            completed: 0,
            total: 0,
            status: "running",
            keeps_awake: false,
        }
    }

    /// Runs the real steps, except that `inject` may answer a step instead.
    struct Injected<'a, F> {
        steps: GameInstallSteps<'a>,
        inject: F,
    }

    impl<F: FnMut(InstallStep) -> Option<StepOutcome>> InstallSteps for Injected<'_, F> {
        fn run(&mut self, step: InstallStep) -> StepOutcome {
            match (self.inject)(step) {
                Some(outcome) => outcome,
                None => self.steps.run(step),
            }
        }
    }

    impl Game {
        fn run(&self, mode: InstallMode) -> (InstallResult, Vec<InstallProgressEvent>) {
            self.run_injected(mode, |_| None)
        }

        fn run_injected(
            &self,
            mode: InstallMode,
            inject: impl FnMut(InstallStep) -> Option<StepOutcome>,
        ) -> (InstallResult, Vec<InstallProgressEvent>) {
            let mut events = Vec::new();
            let result = match begin_install(&self.state, &self.data, &self.profile_id, mode, "th")
                .expect("begin install")
            {
                Begun::Refused(result) => result,
                Begun::Started(plan, claim) => {
                    let mut steps = Injected {
                        steps: GameInstallSteps {
                            state: &self.state,
                            local_data_dir: &self.data,
                            plan: &plan,
                        },
                        inject,
                    };
                    run_install_steps(&plan, claim, &mut steps, &mut |event| events.push(event))
                }
            };
            (result, events)
        }

        fn marker_status(&self) -> crate::GameProfilePatchMarkerStatus {
            crate::patch_marker_status_for_game_root(self.profile_id.clone(), &self.root)
                .expect("marker status")
        }

        fn installed(&self) -> bool {
            let status = self.marker_status();
            status.state == "current"
                && status
                    .marker
                    .is_some_and(|marker| marker.operation_status == OperationStatus::Verified)
        }

        /// Every game file except Kotone's own record folder.
        fn game_files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
            fn collect(dir: &Path, root: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
                for entry in fs::read_dir(dir).expect("read game dir") {
                    let path = entry.expect("dir entry").path();
                    let relative = path.strip_prefix(root).expect("inside root").to_path_buf();
                    if relative.starts_with(GAME_MARKER_DIR) {
                        continue;
                    }
                    if path.is_dir() {
                        collect(&path, root, files);
                    } else {
                        files.insert(relative, fs::read(&path).expect("read game file"));
                    }
                }
            }
            let mut files = BTreeMap::new();
            collect(&self.root, &self.root, &mut files);
            files
        }

        /// Where Apply keeps the original of a game file it replaces.
        fn backup_of(&self, relative_path: &str) -> PathBuf {
            self.root
                .join(GAME_MARKER_DIR)
                .join("backup")
                .join(relative_path)
        }

        /// Moves the kept originals to where earlier versions put them: beside the staged
        /// translation in the app data, with only the marker naming the place.
        fn keep_originals_like_an_earlier_version(&self, original: &BTreeMap<PathBuf, Vec<u8>>) {
            let backup_root = crate::k4_static_patch_artifact_root(&self.data, &self.job.job_id)
                .expect("artifact root")
                .join(".kotone-backup");
            let mut marker = self.marker_status().marker.expect("marker");
            marker.backup_paths = marker
                .generated_files
                .iter()
                .map(|file| {
                    let backup = backup_root.join(&file.relative_path);
                    let content = &original[Path::new(&file.relative_path)];
                    write_file(&backup, std::str::from_utf8(content).expect("utf-8"));
                    backup
                })
                .collect();
            fs::remove_dir_all(self.backup_of("")).expect("no backup in the game folder");
            fs::write(
                translation_job::static_patch_game_marker_path(&self.root),
                serde_json::to_vec(&marker).expect("marker json"),
            )
            .expect("marker of an earlier version");
        }

        fn job_state(&self) -> TranslationJobState {
            self.state
                .cache
                .lock()
                .expect("cache")
                .get_translation_job(&self.job.job_id)
                .expect("read job")
                .expect("job")
                .job_state
        }

        fn installed_text(&self) -> String {
            let marker = self.marker_status().marker.expect("marker");
            fs::read_to_string(self.root.join(&marker.generated_files[0].relative_path))
                .expect("read installed file")
        }
    }

    fn steps_seen(events: &[InstallProgressEvent]) -> Vec<(InstallStep, StepStatus)> {
        events
            .iter()
            .map(|event| (event.step, event.status))
            .collect()
    }

    fn assert_refused(result: &InstallResult, code: InstallCode) {
        assert_eq!(result.code, code, "{result:#?}");
        assert!(!result.succeeded);
        assert_eq!(result.game_folder, GameFolderState::Unchanged);
        assert_eq!(result.failed_step, None);
    }

    #[test]
    fn install_runs_every_step_and_ends_verified_with_the_patch_marked_applied() {
        let game = game("install_happy", RENPY, true);
        let original = game.game_files();

        let (result, events) = game.run(InstallMode::Install);

        assert_eq!(result.code, InstallCode::InstallDone, "{result:#?}");
        assert!(result.succeeded);
        assert_eq!(result.game_folder, GameFolderState::Translated);
        assert_eq!(result.failed_step, None);
        assert_eq!(result.job_id.as_deref(), Some(game.job.job_id.as_str()));
        use InstallStep::*;
        use StepStatus::*;
        assert_eq!(
            steps_seen(&events),
            [
                (Build, Running),
                (Build, Done),
                (DryRun, Running),
                (DryRun, Done),
                (Apply, Running),
                (Apply, Done),
                (Verify, Running),
                (Verify, Done),
            ]
        );
        assert!(events.iter().all(|event| event.code.is_none()
            && event.profile_id == game.profile_id
            && event.mode == InstallMode::Install));
        assert!(game.installed(), "{:#?}", game.marker_status());
        assert_ne!(game.game_files(), original);
        assert!(game.installed_text().contains(FIXTURE_TRANSLATION));
        let status = game
            .state
            .translation_installs
            .status(Some(&game.profile_id));
        assert_eq!(status.active, None);
        assert_eq!(status.last_result, Some(result));
    }

    #[test]
    fn installing_again_with_this_patch_in_place_skips_the_build_and_checks_again() {
        let game = game("install_again", RENPY, true);
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );

        let (result, events) = game.run(InstallMode::Install);

        assert_eq!(result.code, InstallCode::InstallDone, "{result:#?}");
        assert_eq!(
            (events[0].step, events[0].status),
            (InstallStep::Build, StepStatus::Skipped)
        );
        assert!(game.installed());
    }

    #[test]
    fn update_removes_the_installed_patch_then_installs_and_verifies_the_new_text() {
        let game = game("update_happy", RENPY, true);
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        let correction = crate::ManualCorrectionRequest {
            profile_id: game.profile_id.clone(),
            source_text: "Hello there.".to_string(),
            corrected_text: CORRECTED_TRANSLATION.to_string(),
        };
        let saved = crate::save_manual_correction_in_cache(
            &game.state.cache.lock().expect("cache"),
            &correction,
        )
        .expect("save correction");
        assert_eq!(saved.updated_units, 1);
        assert!(!game.installed_text().contains(CORRECTED_TRANSLATION));

        let (result, events) = game.run(InstallMode::Update);

        assert_eq!(result.code, InstallCode::InstallDone, "{result:#?}");
        assert_eq!(result.game_folder, GameFolderState::Translated);
        use InstallStep::*;
        use StepStatus::*;
        assert_eq!(
            steps_seen(&events),
            [
                (Remove, Running),
                (Remove, Done),
                (Build, Running),
                (Build, Done),
                (DryRun, Running),
                (DryRun, Done),
                (Apply, Running),
                (Apply, Done),
                (Verify, Running),
                (Verify, Done),
            ]
        );
        assert!(game.installed());
        assert!(game.installed_text().contains(CORRECTED_TRANSLATION));
    }

    #[test]
    fn update_without_an_installed_patch_skips_remove() {
        let game = game("update_not_installed", RENPY, true);

        let (result, events) = game.run(InstallMode::Update);

        assert_eq!(result.code, InstallCode::InstallDone, "{result:#?}");
        assert_eq!(
            (events[0].step, events[0].status),
            (InstallStep::Remove, StepStatus::Skipped)
        );
        assert!(game.installed());
    }

    #[test]
    fn uninstall_restores_the_original_bytes_of_new_and_replaced_files() {
        for (name, engine) in [
            ("uninstall_renpy", RENPY),
            ("uninstall_rpg_maker", RPG_MAKER),
        ] {
            let game = game(name, engine, true);
            let original = game.game_files();
            assert_eq!(
                game.run(InstallMode::Install).0.code,
                InstallCode::InstallDone
            );
            assert_ne!(
                game.game_files(),
                original,
                "{engine}: the install changed the game"
            );

            let (result, events) = game.run(InstallMode::Uninstall);

            assert_eq!(
                result.code,
                InstallCode::RemoveDone,
                "{engine}: {result:#?}"
            );
            assert!(result.succeeded);
            assert_eq!(result.game_folder, GameFolderState::Original);
            assert_eq!(
                steps_seen(&events),
                [
                    (InstallStep::Remove, StepStatus::Running),
                    (InstallStep::Remove, StepStatus::Done)
                ]
            );
            assert_eq!(
                game.game_files(),
                original,
                "{engine}: original bytes are back"
            );
            assert_eq!(
                game.marker_status()
                    .marker
                    .expect("marker")
                    .operation_status,
                OperationStatus::Removed
            );
            assert_refused(
                &game.run(InstallMode::Uninstall).0,
                InstallCode::NotInstalled,
            );
        }
    }

    #[test]
    fn a_failure_at_each_step_stops_the_run_with_its_code_and_never_reports_success() {
        use GameFolderState as Folder;
        use InstallCode as Code;
        use InstallStep::*;
        let refused = |codes: &[&str]| StepOutcome::Refused {
            blocker_codes: codes.iter().map(|code| code.to_string()).collect(),
            detail: "injected".to_string(),
        };
        let not_recorded = StepOutcome::NotRecorded {
            detail: "injected".to_string(),
        };
        let partly = StepOutcome::PartlyChanged {
            detail: "injected".to_string(),
        };
        let failed = StepOutcome::Failed {
            detail: "injected".to_string(),
        };
        let update = InstallMode::Update;
        let cases = [
            (
                update,
                Remove,
                refused(&[]),
                Code::RemoveFailed,
                Folder::Unchanged,
            ),
            (
                update,
                Remove,
                not_recorded.clone(),
                Code::RemoveFailed,
                Folder::Original,
            ),
            (
                update,
                Remove,
                failed.clone(),
                Code::RemoveFailed,
                Folder::Unknown,
            ),
            (
                update,
                Build,
                refused(&["source_fingerprint_changed"]),
                Code::GameFilesChanged,
                Folder::Original,
            ),
            (
                update,
                Build,
                refused(&["job_state_not_translatable"]),
                Code::BuildFailed,
                Folder::Original,
            ),
            (
                update,
                Build,
                failed.clone(),
                Code::BuildFailed,
                Folder::Original,
            ),
            (
                update,
                DryRun,
                refused(&["destination_conflict_unowned"]),
                Code::CheckFailed,
                Folder::Original,
            ),
            (
                update,
                DryRun,
                refused(&["readiness_report_changed"]),
                Code::GameFilesChanged,
                Folder::Original,
            ),
            (
                update,
                Apply,
                refused(&[]),
                Code::ApplyFailedRestored,
                Folder::Original,
            ),
            (
                update,
                Apply,
                not_recorded.clone(),
                Code::ApplyFailedIncomplete,
                Folder::Unknown,
            ),
            (
                update,
                Apply,
                partly.clone(),
                Code::ApplyFailedIncomplete,
                Folder::Mixed,
            ),
            (
                update,
                Apply,
                failed.clone(),
                Code::ApplyFailedIncomplete,
                Folder::Unknown,
            ),
            (
                update,
                Verify,
                refused(&[]),
                Code::VerifyFailed,
                Folder::Unknown,
            ),
            (
                update,
                Verify,
                not_recorded.clone(),
                Code::VerifyFailed,
                Folder::Translated,
            ),
            (
                update,
                Verify,
                failed.clone(),
                Code::VerifyFailed,
                Folder::Unknown,
            ),
            (
                InstallMode::Install,
                Build,
                refused(&["accepted_translation_units_unavailable"]),
                Code::BuildFailed,
                Folder::Unchanged,
            ),
            (
                InstallMode::Install,
                DryRun,
                failed.clone(),
                Code::CheckFailed,
                Folder::Unchanged,
            ),
            (
                InstallMode::Install,
                Apply,
                refused(&[]),
                Code::ApplyFailedRestored,
                Folder::Unchanged,
            ),
            (
                InstallMode::Uninstall,
                Remove,
                refused(&[]),
                Code::RemoveFailed,
                Folder::Unchanged,
            ),
        ];
        for (index, (mode, failing_step, outcome, code, folder)) in cases.into_iter().enumerate() {
            let game = game(&format!("inject_{index}"), RENPY, true);
            if mode != InstallMode::Install {
                assert_eq!(game.run(InstallMode::Install).0.code, Code::InstallDone);
            }
            let (result, events) =
                game.run_injected(mode, |step| (step == failing_step).then(|| outcome.clone()));

            let case = format!("case {index}: {mode:?} {failing_step:?} {outcome:?}");
            assert_eq!(result.code, code, "{case}: {result:#?}");
            assert_eq!(result.game_folder, folder, "{case}");
            assert!(!result.succeeded, "{case}");
            assert_eq!(result.failed_step, Some(failing_step), "{case}");
            assert_eq!(result.detail.as_deref(), Some("injected"), "{case}");
            let last = events.last().expect("events");
            assert_eq!(
                (last.step, last.status, last.code),
                (failing_step, StepStatus::Failed, Some(code)),
                "{case}: the failing step is the last one reported"
            );
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.status == StepStatus::Failed)
                    .count(),
                1,
                "{case}"
            );
            let status = game
                .state
                .translation_installs
                .status(Some(&game.profile_id));
            assert_eq!(status.active, None, "{case}");
            assert_eq!(status.last_result, Some(result), "{case}");
        }
    }

    #[test]
    fn a_real_verify_failure_after_apply_is_reported_as_a_failure() {
        let game = game("verify_fails", RENPY, true);
        let (result, events) = game.run_injected(InstallMode::Install, |step| {
            if step == InstallStep::Verify {
                let marker = game.marker_status().marker.expect("applied marker");
                write_file(
                    &game.root.join(&marker.generated_files[0].relative_path),
                    "changed after apply\n",
                );
            }
            None
        });

        assert_eq!(result.code, InstallCode::VerifyFailed, "{result:#?}");
        assert!(!result.succeeded);
        assert_eq!(result.failed_step, Some(InstallStep::Verify));
        assert!(result
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains("destination_hash_mismatch")));
        assert_eq!(
            events.last().map(|event| event.status),
            Some(StepStatus::Failed)
        );
        assert!(!game.installed());
    }

    #[test]
    fn a_real_change_to_the_game_after_translation_is_reported_as_changed_files() {
        let game = game("files_changed", RENPY, true);
        write_file(
            &game.root.join("game/script.rpy"),
            "label start:\n    \"A different line.\"\n",
        );

        let (result, events) = game.run(InstallMode::Install);

        assert_eq!(result.code, InstallCode::GameFilesChanged, "{result:#?}");
        assert_eq!(result.failed_step, Some(InstallStep::Build));
        assert_eq!(result.game_folder, GameFolderState::Unchanged);
        assert_eq!(events.len(), 2, "nothing after the build ran");
        assert!(!game.root.join("game/tl").exists());
        assert_eq!(
            game.job_state(),
            TranslationJobState::StaleSourceChanged,
            "the Library can offer to translate what is new"
        );
    }

    #[test]
    fn an_update_for_a_game_that_changed_keeps_the_installed_translation() {
        let game = rpg_maker_game_with_two_maps("update_changed_game");
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        write_file(
            &game.root.join(MAP_002),
            &RPG_MAKER_SECOND_MAP.replace("Good night.", "Good morning."),
        );
        let before = game.game_files();

        let (update, events) = game.run(InstallMode::Update);

        assert_eq!(update.code, InstallCode::GameFilesChanged, "{update:#?}");
        assert_eq!(update.failed_step, Some(InstallStep::Remove));
        assert_eq!(update.game_folder, GameFolderState::Unchanged);
        assert_eq!(events.len(), 2, "nothing after the check ran");
        assert_eq!(game.game_files(), before, "no game file changed");
        assert_eq!(game.job_state(), TranslationJobState::StaleSourceChanged);
    }

    #[test]
    fn a_translation_is_removed_after_the_game_was_updated_or_moved() {
        let mut game = rpg_maker_game_with_two_maps("remove_updated_game");
        let original = game.game_files();
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        let updated_map = RPG_MAKER_SECOND_MAP.replace("Good night.", "Good morning.");
        write_file(&game.root.join(MAP_002), &updated_map);
        let new_map = "www/data/Map003.json";
        write_file(&game.root.join(new_map), RPG_MAKER_SECOND_MAP);
        let moved = game.root.with_extension("moved");
        fs::rename(&game.root, &moved).expect("move the game");
        game.root = moved;
        game.state
            .cache
            .lock()
            .expect("cache")
            .execute_profile_test_sql(&format!(
                "UPDATE game_profiles SET canonical_installation_path = '{}' WHERE profile_id = '{}'",
                game.root.to_string_lossy(),
                game.profile_id
            ))
            .expect("relink the game");

        let (result, _) = game.run(InstallMode::Uninstall);

        assert_eq!(result.code, InstallCode::RemoveDone, "{result:#?}");
        let files = game.game_files();
        assert_eq!(files[Path::new(MAP_001)], original[Path::new(MAP_001)]);
        assert_eq!(
            files[Path::new(MAP_002)],
            updated_map.as_bytes(),
            "the updated file is the game's own and stays"
        );
        assert_eq!(files[Path::new(new_map)], RPG_MAKER_SECOND_MAP.as_bytes());
        assert!(
            !game.backup_of("").exists(),
            "the copies of the originals are cleaned up"
        );
    }

    #[test]
    fn a_translation_another_saved_game_installed_is_removed() {
        let installed = game("remove_other_profile", RPG_MAKER, true);
        let program = installed.root.join("Game.exe");
        write_file(&program, "program");
        let original = installed.game_files();
        assert_eq!(
            installed.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        // The Library was lost, and the game added again by its program.
        let state = test_app_state();
        let profile_id = state
            .cache
            .lock()
            .expect("cache")
            .create_game_profile(profiles::CreateGameProfileRequest {
                engine: RPG_MAKER.to_string(),
                canonical_executable_path: Some(program.to_string_lossy().to_string()),
                ..profile_request(&installed.root)
            })
            .expect("create profile")
            .profile
            .profile_id;
        assert_ne!(profile_id, installed.profile_id);
        let Begun::Started(plan, claim) = begin_install(
            &state,
            &installed.data,
            &profile_id,
            InstallMode::Uninstall,
            "th",
        )
        .expect("begin") else {
            panic!("the translation in the folder can be removed");
        };
        let mut steps = GameInstallSteps {
            state: &state,
            local_data_dir: &installed.data,
            plan: &plan,
        };

        let result = run_install_steps(&plan, claim, &mut steps, &mut |_| {});

        assert_eq!(result.code, InstallCode::RemoveDone, "{result:#?}");
        assert_eq!(installed.game_files(), original);
    }

    #[test]
    fn a_game_file_an_earlier_version_left_half_written_is_put_back() {
        let game = game("torn_by_earlier_version", RPG_MAKER, true);
        let original = game.game_files();
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        game.keep_originals_like_an_earlier_version(&original);
        let installed = fs::read(game.root.join(MAP_001)).expect("installed map");
        fs::write(game.root.join(MAP_001), &installed[..installed.len() / 2])
            .expect("half of the translated file");

        let (result, _) = game.run(InstallMode::Uninstall);

        assert_eq!(result.code, InstallCode::RemoveDone, "{result:#?}");
        assert_eq!(game.game_files(), original);
    }

    #[test]
    fn installing_again_over_an_earlier_version_keeps_its_originals_findable() {
        let game = game("reinstall_over_earlier_version", RPG_MAKER, true);
        let original = game.game_files();
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        game.keep_originals_like_an_earlier_version(&original);

        let again = game.run(InstallMode::Install).0;
        let removed = game.run(InstallMode::Uninstall).0;

        assert_eq!(again.code, InstallCode::InstallDone, "{again:#?}");
        assert_eq!(removed.code, InstallCode::RemoveDone, "{removed:#?}");
        assert_eq!(game.game_files(), original);
    }

    #[test]
    fn install_is_refused_while_the_game_translates() {
        let game = game("refuse_translating", RENPY, true);
        crate::register_k4_generation(&game.state, test_run(&game.profile_id))
            .expect("register translation");

        let (result, events) = game.run(InstallMode::Install);

        assert_refused(&result, InstallCode::TranslationRunning);
        assert!(events.is_empty());
        assert!(!game.root.join("game/tl").exists());
        assert_eq!(
            game.state
                .translation_installs
                .status(Some(&game.profile_id)),
            InstallStatus {
                active: None,
                last_result: None
            },
            "a refusal is not stored as the game's result"
        );
    }

    #[test]
    fn install_is_refused_when_the_game_folder_is_missing() {
        let game = game("refuse_missing_folder", RENPY, true);
        fs::remove_dir_all(&game.root).expect("remove game folder");

        assert_refused(
            &game.run(InstallMode::Install).0,
            InstallCode::GameFolderMissing,
        );
        assert_refused(
            &game.run(InstallMode::Uninstall).0,
            InstallCode::GameFolderMissing,
        );
    }

    #[test]
    fn a_line_that_kept_failing_its_check_stays_original_and_does_not_hold_the_rest_back() {
        let game = game("install_without_failed_line", RPG_MAKER, false);
        let failed = translation_job::translation_result_from_provider_failure(
            &game.job.frozen_units[1],
            "output_not_target_script",
            "The line stayed in its own language.",
        );
        let save = |results: &[TranslationJobUnitTranslationResult]| {
            game.state
                .cache
                .lock()
                .expect("cache")
                .upsert_translation_job_unit_results(&game.job.job_id, results)
                .expect("save results");
        };
        save(&[
            translation_job::translation_result_from_provider_failure(
                &game.job.frozen_units[0],
                "output_not_target_script",
                "The line stayed in its own language.",
            ),
            failed.clone(),
        ]);
        let (nothing_translated, _) = game.run(InstallMode::Install);
        save(&[accepted_results_for_job(&game.job).remove(0), failed]);

        let (result, _) = game.run(InstallMode::Install);

        assert_refused(&nothing_translated, InstallCode::NotTranslatedYet);
        assert_eq!(result.code, InstallCode::InstallDone, "{result:#?}");
        let text = game.installed_text();
        assert!(text.contains(FIXTURE_TRANSLATION), "{text}");
        assert!(!text.contains("Hello there."), "{text}");
        assert!(
            text.contains("Please talk to the angel on the left."),
            "{text}"
        );
    }

    #[test]
    fn install_is_refused_until_every_line_was_tried() {
        let untranslated = game("refuse_untranslated", RENPY, false);
        assert_refused(
            &untranslated.run(InstallMode::Install).0,
            InstallCode::NotTranslatedYet,
        );

        let partial = game("refuse_partial", RENPY, false);
        partial
            .state
            .cache
            .lock()
            .expect("cache")
            .upsert_translation_job_unit_results(
                &partial.job.job_id,
                &accepted_results_for_job(&partial.job)[..1],
            )
            .expect("save one line");
        let (result, _) = partial.run(InstallMode::Update);
        assert_refused(&result, InstallCode::NotTranslatedYet);
        assert_eq!(
            result.detail.as_deref(),
            Some("1 of 2 lines are translated.")
        );

        let state = test_app_state();
        let root = temp_root("refuse_no_job");
        write_game_files(&root, RENPY);
        let profile_id = state
            .cache
            .lock()
            .expect("cache")
            .create_game_profile(profile_request(&root))
            .expect("create profile")
            .profile
            .profile_id;
        let begun =
            begin_install(&state, &root, &profile_id, InstallMode::Install, "th").expect("begin");
        let _ = fs::remove_dir_all(&root);
        let Begun::Refused(no_job) = begun else {
            panic!("a game without a translation must be refused");
        };
        assert_refused(&no_job, InstallCode::NotTranslatedYet);
    }

    #[test]
    fn install_is_refused_when_kotones_game_record_is_unreadable_or_older() {
        let unreadable = game("refuse_marker_unreadable", RENPY, true);
        write_file(
            &translation_job::static_patch_game_marker_path(&unreadable.root),
            "not a marker",
        );
        assert_refused(
            &unreadable.run(InstallMode::Install).0,
            InstallCode::GameMarkerUnreadable,
        );

        let older = game("refuse_older_patch", RENPY, true);
        assert_eq!(
            older.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        let newer_job = {
            let cache = older.state.cache.lock().expect("cache");
            cache
                .execute_profile_test_sql(&format!(
                    "UPDATE translation_jobs SET created_at = '2000-01-01 00:00:00' WHERE job_id = '{}'",
                    older.job.job_id
                ))
                .expect("age the installed job");
            write_file(
                &older.root.join("game/script.rpy"),
                "label start:\n    \"A newer line.\"\n",
            );
            let profile = cache
                .get_game_profile(&older.profile_id)
                .expect("get profile")
                .expect("profile");
            let (job, _) = create_ready_job(&cache, &profile);
            cache
                .upsert_translation_job_unit_results(&job.job_id, &accepted_results_for_job(&job))
                .expect("translate the newer job");
            job
        };
        assert_ne!(newer_job.job_id, older.job.job_id);
        assert_refused(
            &older.run(InstallMode::Install).0,
            InstallCode::OlderTranslationInstalled,
        );
    }

    #[test]
    fn an_update_of_a_translation_that_cannot_be_built_keeps_the_installed_patch() {
        let game = game("refuse_blocked_update", RENPY, true);
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        game.state
            .cache
            .lock()
            .expect("cache")
            .execute_profile_test_sql(&format!(
                "UPDATE translation_jobs SET job_state = 'blocked_manual_review' WHERE job_id = '{}'",
                game.job.job_id
            ))
            .expect("block the job");

        let (result, events) = game.run(InstallMode::Update);

        assert_refused(&result, InstallCode::BuildFailed);
        assert!(events.is_empty(), "nothing ran, not even Remove");
        assert!(game.installed(), "the installed patch is kept");
    }

    #[test]
    fn a_second_install_is_refused_while_one_runs_and_does_not_replace_its_result() {
        let game = game("concurrent_same_game", RENPY, true);
        let other_root = temp_root("concurrent_other_game");
        let (other_id, _) = add_game(&game.state, &other_root, RENPY, true);
        let (started_tx, started_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel::<()>();

        let (first, status_while_running, refusals) = std::thread::scope(|scope| {
            let installing = &game;
            let first = scope.spawn(move || {
                installing.run_injected(InstallMode::Install, |step| {
                    if step == InstallStep::Apply {
                        started_tx.send(()).expect("signal");
                        go_rx.recv().expect("wait");
                    }
                    None
                })
            });
            started_rx.recv().expect("the first install is applying");
            let status = game
                .state
                .translation_installs
                .status(Some(&game.profile_id));
            let refusals =
                [game.profile_id.as_str(), other_id.as_str()].map(
                    |profile_id| match begin_install(
                        &game.state,
                        &game.data,
                        profile_id,
                        InstallMode::Install,
                        "th",
                    )
                    .expect("begin")
                    {
                        Begun::Refused(result) => result,
                        Begun::Started(..) => panic!("only one install may run"),
                    },
                );
            go_tx.send(()).expect("release");
            (first.join().expect("first install"), status, refusals)
        });
        let _ = fs::remove_dir_all(&other_root);

        let active = status_while_running.active.expect("an install is running");
        assert_eq!(active.profile_id, game.profile_id);
        assert_eq!(active.step, Some(InstallStep::Apply));
        assert_eq!(active.mode, InstallMode::Install);
        assert_eq!(active.game_name, "K4 Command Fixture");
        for refusal in &refusals {
            assert_refused(refusal, InstallCode::AnotherInstallRunning);
        }
        assert_eq!(first.0.code, InstallCode::InstallDone, "{:#?}", first.0);
        let status = game
            .state
            .translation_installs
            .status(Some(&game.profile_id));
        assert_eq!(status.active, None);
        assert_eq!(status.last_result, Some(first.0));
        assert_eq!(
            game.state
                .translation_installs
                .status(Some(&other_id))
                .last_result,
            None
        );
    }

    #[test]
    fn a_claim_dropped_without_a_result_frees_the_install_slot() {
        let game = game("dropped_claim", RENPY, true);
        let begun = begin_install(
            &game.state,
            &game.data,
            &game.profile_id,
            InstallMode::Install,
            "th",
        )
        .expect("begin");
        let Begun::Started(_plan, claim) = begun else {
            panic!("the install starts");
        };
        assert!(game.state.translation_installs.any_running());
        assert!(game
            .state
            .translation_installs
            .running_for(&game.profile_id));

        drop(claim);

        assert!(!game.state.translation_installs.any_running());
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
    }

    #[test]
    fn a_translation_does_not_start_while_its_game_installs() {
        let game = game("translation_waits_for_install", RENPY, true);
        let begun = begin_install(
            &game.state,
            &game.data,
            &game.profile_id,
            InstallMode::Install,
            "th",
        )
        .expect("begin");
        let Begun::Started(_plan, claim) = begun else {
            panic!("the install starts");
        };

        let refused = crate::register_k4_generation(&game.state, test_run(&game.profile_id))
            .expect_err("this game's files are changing");
        assert!(refused.contains("[K4_INSTALL_RUNNING]"), "{refused}");
        crate::register_k4_generation(&game.state, test_run("profile-other"))
            .expect("another game may be translated");
        drop(claim);
    }

    #[test]
    fn modes_and_codes_serialize_to_their_documented_names() {
        assert_eq!(InstallMode::parse("install"), Some(InstallMode::Install));
        assert_eq!(InstallMode::parse("update"), Some(InstallMode::Update));
        assert_eq!(
            InstallMode::parse("uninstall"),
            Some(InstallMode::Uninstall)
        );
        assert_eq!(InstallMode::parse("Install"), None);
        let json = serde_json::to_value(InstallProgressEvent {
            profile_id: "gp_a".to_string(),
            mode: InstallMode::Update,
            step: InstallStep::DryRun,
            status: StepStatus::Failed,
            code: Some(InstallCode::ApplyFailedIncomplete),
        })
        .expect("event json");
        assert_eq!(
            json,
            serde_json::json!({
                "profile_id": "gp_a",
                "mode": "update",
                "step": "dry_run",
                "status": "failed",
                "code": "APPLY_FAILED_INCOMPLETE"
            })
        );
        assert_eq!(
            serde_json::to_value(GameFolderState::Mixed).expect("folder json"),
            "mixed"
        );
    }

    /// What Ren'Py writes the first time the game runs: the installed script compiled beside
    /// it, and the game's own script compiled.
    fn play_renpy_game(game: &Game) {
        let marker = game.marker_status().marker.expect("marker");
        for script in [
            marker.generated_files[0].relative_path.as_str(),
            "game/script.rpy",
        ] {
            write_file(
                &game.root.join(format!("{script}c")),
                "compiled by Ren'Py when the game runs",
            );
        }
    }

    #[test]
    fn a_renpy_game_played_after_install_can_be_installed_again_updated_and_removed() {
        let game = game("played_renpy", RENPY, true);
        let original = game.game_files();
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );

        play_renpy_game(&game);
        let (install_again, _) = game.run(InstallMode::Install);
        let (update, _) = game.run(InstallMode::Update);
        play_renpy_game(&game);
        let (uninstall, _) = game.run(InstallMode::Uninstall);
        let mut left = game.game_files();
        let game_compiled_script = left.remove(Path::new("game/script.rpyc"));

        assert_eq!(
            install_again.code,
            InstallCode::InstallDone,
            "{install_again:#?}"
        );
        assert_eq!(update.code, InstallCode::InstallDone, "{update:#?}");
        assert_eq!(uninstall.code, InstallCode::RemoveDone, "{uninstall:#?}");
        assert_eq!(uninstall.game_folder, GameFolderState::Original);
        assert!(
            game_compiled_script.is_some(),
            "the game's own file is kept"
        );
        assert_eq!(
            left, original,
            "no translation file or compiled copy is left"
        );
        assert!(!game.root.join("game/tl").exists());
    }

    #[test]
    fn a_removal_that_was_not_recorded_is_finished_by_removing_again() {
        for (name, engine) in [
            ("unrecorded_remove_renpy", RENPY),
            ("unrecorded_remove_rpg", RPG_MAKER),
        ] {
            let game = game(name, engine, true);
            let original = game.game_files();
            assert_eq!(
                game.run(InstallMode::Install).0.code,
                InstallCode::InstallDone
            );
            let marker_path = translation_job::static_patch_game_marker_path(&game.root);
            let installed_marker = fs::read(&marker_path).expect("installed marker");
            assert_eq!(
                game.run(InstallMode::Uninstall).0.code,
                InstallCode::RemoveDone
            );
            // The files are original again, but the record still says installed.
            fs::write(&marker_path, &installed_marker).expect("an unrecorded removal");
            let start_allowed = crate::ensure_no_applied_k4_patch(&game.root).is_ok();

            let (again, _) = game.run(InstallMode::Uninstall);

            assert!(
                start_allowed,
                "{engine}: no translated file is left to keep a new translation out"
            );
            assert_eq!(again.code, InstallCode::RemoveDone, "{engine}: {again:#?}");
            assert_eq!(game.game_files(), original, "{engine}");
            assert_eq!(
                game.marker_status()
                    .marker
                    .expect("marker")
                    .operation_status,
                OperationStatus::Removed,
                "{engine}"
            );
            assert!(crate::ensure_no_applied_k4_patch(&game.root).is_ok());
        }
    }

    #[test]
    fn a_lost_original_is_reported_and_a_repaired_game_finishes_the_removal() {
        let game = rpg_maker_game_with_two_maps("remove_lost_original");
        let original = game.game_files();
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        fs::remove_file(game.backup_of(MAP_001)).expect("lose one saved original");

        let (stopped, _) = game.run(InstallMode::Uninstall);
        let after_stop = game.game_files();
        let start_refused = crate::ensure_no_applied_k4_patch(&game.root).is_err();
        // The store's "verify game files" downloads the original again.
        fs::write(game.root.join(MAP_001), &original[Path::new(MAP_001)]).expect("repair the game");
        let (again, _) = game.run(InstallMode::Uninstall);

        assert_eq!(stopped.code, InstallCode::OriginalsLost, "{stopped:#?}");
        assert_eq!(stopped.game_folder, GameFolderState::Mixed);
        assert!(stopped
            .detail
            .as_deref()
            .is_some_and(|detail| detail.contains(MAP_001) && !detail.contains(MAP_002)));
        assert_eq!(
            after_stop[Path::new(MAP_002)],
            original[Path::new(MAP_002)],
            "the other file is original again"
        );
        assert!(start_refused, "a translated file is still in the game");
        assert_eq!(again.code, InstallCode::RemoveDone, "{again:#?}");
        assert_eq!(game.game_files(), original);
    }

    #[test]
    fn a_translation_is_removed_without_kotones_app_data() {
        for (name, engine) in [
            ("remove_without_app_data_renpy", RENPY),
            ("remove_without_app_data_rpg", RPG_MAKER),
        ] {
            let game = game(name, engine, true);
            let original = game.game_files();
            assert_eq!(
                game.run(InstallMode::Install).0.code,
                InstallCode::InstallDone
            );
            fs::remove_dir_all(&game.data).expect("lose Kotone's app data");

            let (result, _) = game.run(InstallMode::Uninstall);

            assert_eq!(
                result.code,
                InstallCode::RemoveDone,
                "{engine}: {result:#?}"
            );
            assert_eq!(game.game_files(), original, "{engine}");
        }
    }

    #[test]
    fn after_a_failed_check_the_translation_stays_recorded_until_it_is_removed() {
        let game = game("verify_failed_recorded", RENPY, true);
        let original = game.game_files();
        let mut patched = None;
        let (failed, _) = game.run_injected(InstallMode::Install, |step| {
            if step == InstallStep::Verify {
                let marker = game.marker_status().marker.expect("applied marker");
                let path = game.root.join(&marker.generated_files[0].relative_path);
                let bytes = fs::read(&path).expect("read the installed file");
                fs::write(&path, [bytes.as_slice(), b"# changed\n"].concat()).expect("change it");
                patched = Some((path, bytes));
            }
            None
        });
        let (path, patched_bytes) = patched.expect("the check ran");
        let start_refused = crate::ensure_no_applied_k4_patch(&game.root).is_err();
        let (remove_changed, _) = game.run(InstallMode::Uninstall);
        fs::write(&path, &patched_bytes).expect("the installed file is whole again");
        let (install_again, events) = game.run(InstallMode::Install);
        let job_state = game.job_state();
        let (uninstall, _) = game.run(InstallMode::Uninstall);

        assert_eq!(failed.code, InstallCode::VerifyFailed, "{failed:#?}");
        assert!(
            start_refused,
            "a new translation never scans the patched files"
        );
        assert_eq!(
            remove_changed.code,
            InstallCode::RemoveFailed,
            "{remove_changed:#?}"
        );
        assert_eq!(
            remove_changed.failed_step,
            Some(InstallStep::Remove),
            "the recorded translation is found"
        );
        assert_eq!(remove_changed.game_folder, GameFolderState::Unchanged);
        assert_eq!(
            install_again.code,
            InstallCode::InstallDone,
            "{install_again:#?}"
        );
        assert_eq!(
            (events[0].step, events[0].status),
            (InstallStep::Build, StepStatus::Skipped),
            "nothing is built from the patched folder"
        );
        assert_eq!(job_state, TranslationJobState::ReadyForTranslation);
        assert_eq!(uninstall.code, InstallCode::RemoveDone, "{uninstall:#?}");
        assert_eq!(game.game_files(), original);
    }

    #[test]
    fn a_tyranoscript_game_is_installed_and_removed() {
        let game = game("tyrano_install", TYRANO_SCRIPT, true);
        let original = game.game_files();

        let (install, _) = game.run(InstallMode::Install);
        let installed_text = game.installed_text();
        let (uninstall, _) = game.run(InstallMode::Uninstall);

        assert_eq!(install.code, InstallCode::InstallDone, "{install:#?}");
        assert!(
            installed_text.contains(FIXTURE_TRANSLATION),
            "{installed_text}"
        );
        assert_eq!(uninstall.code, InstallCode::RemoveDone, "{uninstall:#?}");
        assert_eq!(game.game_files(), original, "the original scenario is back");
    }

    #[test]
    fn installing_again_after_a_correction_is_refused_in_favour_of_update() {
        let game = game("install_after_correction", RENPY, true);
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        crate::save_manual_correction_in_cache(
            &game.state.cache.lock().expect("cache"),
            &crate::ManualCorrectionRequest {
                profile_id: game.profile_id.clone(),
                source_text: "Hello there.".to_string(),
                corrected_text: CORRECTED_TRANSLATION.to_string(),
            },
        )
        .expect("save correction");

        let (install, events) = game.run(InstallMode::Install);
        let (update, _) = game.run(InstallMode::Update);

        assert_refused(&install, InstallCode::OlderTranslationInstalled);
        assert!(events.is_empty());
        assert_eq!(update.code, InstallCode::InstallDone, "{update:#?}");
        assert!(game.installed_text().contains(CORRECTED_TRANSLATION));
    }

    #[test]
    fn a_half_installed_translation_whose_lines_changed_is_finished_by_update() {
        let game = rpg_maker_game_with_two_maps("half_installed_corrected");
        let original = game.game_files();
        assert_eq!(
            game.run(InstallMode::Install).0.code,
            InstallCode::InstallDone
        );
        // An install that stopped partway: one map is translated, the other is original.
        let map002 = Path::new(MAP_002);
        fs::write(game.root.join(map002), &original[map002]).expect("an original map");
        crate::save_manual_correction_in_cache(
            &game.state.cache.lock().expect("cache"),
            &crate::ManualCorrectionRequest {
                profile_id: game.profile_id.clone(),
                source_text: "Hello there.".to_string(),
                corrected_text: CORRECTED_TRANSLATION.to_string(),
            },
        )
        .expect("save correction");

        let (install, _) = game.run(InstallMode::Install);
        let (update, _) = game.run(InstallMode::Update);
        let map001_text = fs::read_to_string(game.root.join(MAP_001)).expect("Map001");
        let map002_translated = game.game_files()[map002] != original[map002];
        let (uninstall, _) = game.run(InstallMode::Uninstall);

        assert_refused(&install, InstallCode::OlderTranslationInstalled);
        assert_eq!(update.code, InstallCode::InstallDone, "{update:#?}");
        assert!(map001_text.contains(CORRECTED_TRANSLATION));
        assert!(map002_translated);
        assert_eq!(uninstall.code, InstallCode::RemoveDone, "{uninstall:#?}");
        assert_eq!(game.game_files(), original);
    }

    #[test]
    fn a_developer_patch_step_holds_its_game_until_it_ends() {
        let game = game("developer_step", RENPY, true);
        let other_root = temp_root("developer_step_other_game");
        let (other_id, _) = add_game(&game.state, &other_root, RENPY, true);
        let installs = &game.state.translation_installs;

        let claim = installs
            .claim_developer_step(&game.profile_id)
            .expect("claim the game");
        let second_claim_refused = installs.claim_developer_step(&game.profile_id).is_none();
        let (install, events) = game.run(InstallMode::Install);
        let translation = crate::register_k4_generation(&game.state, test_run(&game.profile_id));
        let app_kept_open = installs.any_running();
        let other_game_starts = matches!(
            begin_install(
                &game.state,
                &game.data,
                &other_id,
                InstallMode::Install,
                "th"
            )
            .expect("begin"),
            Begun::Started(..)
        );
        drop(claim);
        let (after, _) = game.run(InstallMode::Install);
        let _ = fs::remove_dir_all(&other_root);

        assert!(second_claim_refused);
        assert_refused(&install, InstallCode::AnotherInstallRunning);
        assert!(events.is_empty());
        assert!(translation
            .expect_err("refused while the files change")
            .contains("[K4_INSTALL_RUNNING]"));
        assert!(app_kept_open, "Quit waits while the step changes files");
        assert!(other_game_starts, "another game is not held");
        assert_eq!(after.code, InstallCode::InstallDone, "{after:#?}");
    }
}
