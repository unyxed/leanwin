//! The real [`Backend`]: this PC, through `lw-engine`.
//!
//! Why it exists: it is the only place the TUI turns screen actions into engine calls. It never
//! touches the Executor or the filesystem itself; every change goes through the engine, whose
//! Guard checks it again right before it happens (S3). Where the undo store, journal and
//! confinement come from is a [`RuntimeSource`], so the end-to-end test can point a run at a
//! test root while this PC's source stays the default.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lw_core::Tier;
use lw_engine::{
    Analysis, Catalog, Control, DeletePlan, EngineError, Environment, FoundPlan, FoundReport, Plan,
    Progress, PurgeReport, PurgeScope, RestoredItem, RunReport, Runtime, ScanReport, Selection,
    now_filetime,
};

use crate::backend::{Backend, RunJob, SettingsChange};
use crate::model::{AnalyzeProgress, Library, Overview, RuleInfo, SystemAction, SystemView};

/// Where a run gets its journal, undo store and Guard context.
pub trait RuntimeSource: Send + Sync {
    /// For a clean of catalog rules.
    fn for_plan(&self, env: &Environment, plan: &Plan) -> Result<Runtime, EngineError>;
    /// For a clean of found folders.
    fn for_found(&self, env: &Environment, plan: &FoundPlan) -> Result<Runtime, EngineError>;
    /// For an analyzer removal.
    fn for_delete(&self, env: &Environment, plan: &DeletePlan) -> Result<Runtime, EngineError>;
    /// For history, restore and purge.
    fn for_undo(&self, env: &Environment) -> Result<Runtime, EngineError>;
}

/// This PC: LeanWin's own folders, the undo store on each drive, and the confinement of the
/// build (S16).
pub struct ThisPc;

impl RuntimeSource for ThisPc {
    fn for_plan(&self, env: &Environment, plan: &Plan) -> Result<Runtime, EngineError> {
        Runtime::this_pc(env, plan, now_filetime())
    }
    fn for_found(&self, env: &Environment, plan: &FoundPlan) -> Result<Runtime, EngineError> {
        Runtime::for_found(env, plan, now_filetime())
    }
    fn for_delete(&self, env: &Environment, plan: &DeletePlan) -> Result<Runtime, EngineError> {
        Runtime::for_delete(env, plan, now_filetime())
    }
    fn for_undo(&self, env: &Environment) -> Result<Runtime, EngineError> {
        Runtime::for_undo(env, now_filetime())
    }
}

/// The engine, for the screens.
pub struct RealBackend {
    catalog: Catalog,
    env: Mutex<Environment>,
    runtimes: Box<dyn RuntimeSource>,
    /// The latest system report, kept so a cleanup is planned from exactly what was shown.
    report: Mutex<Option<lw_engine::system::SystemReport>>,
}

impl RealBackend {
    /// This PC, with the built-in catalog.
    pub fn this_pc() -> Result<RealBackend, String> {
        let catalog = lw_engine::embedded_catalog()
            .map_err(|problems| EngineError::Catalog(problems).to_string())?;
        let env = Environment::detect().map_err(|e| EngineError::Environment(e).to_string())?;
        Ok(RealBackend::with_parts(catalog, env, Box::new(ThisPc)))
    }

    /// Any catalog and environment, with the given source of runtimes (tests).
    #[must_use]
    pub fn with_parts(
        catalog: Catalog,
        env: Environment,
        runtimes: Box<dyn RuntimeSource>,
    ) -> RealBackend {
        RealBackend {
            catalog,
            env: Mutex::new(env),
            runtimes,
            report: Mutex::new(None),
        }
    }

    fn env(&self) -> Result<Environment, String> {
        self.env
            .lock()
            .map(|e| e.clone())
            .map_err(|_| "LeanWin's settings are unavailable (an earlier step failed).".to_string())
    }

    fn overview_of(&self, env: &Environment) -> Overview {
        let rules = self
            .catalog
            .rules()
            .iter()
            .map(|rule| {
                let effective = env.settings.effective(rule);
                RuleInfo {
                    id: rule.id.to_string(),
                    name: rule.name.clone(),
                    group: rule.group.clone(),
                    tier: rule.tier,
                    mode: effective.mode,
                    allowed: lw_engine::allowed_modes(rule),
                    enabled: rule.enabled,
                    note: rule.note.clone(),
                    admin: rule.admin,
                    what: rule.explain.what.clone(),
                    effect: rule.explain.effect.clone(),
                    returns: rule.explain.returns.clone(),
                    quarantines: rule.tier != Tier::Safe
                        && (rule.quarantine_optout_reason.is_none() || rule.quarantine),
                    apps_closed: rule.apps_closed.clone(),
                    can_opt_in: lw_engine::can_opt_in_unverified(rule),
                    opted_in: env.settings.is_opted_in(rule),
                }
            })
            .collect();
        let mut problems = env.settings.problems(&self.catalog);
        problems.extend(env.exclusion_problems.iter().cloned());
        Overview {
            rules,
            drives: lw_engine::fixed_drives(),
            admin: lw_engine::is_elevated(),
            problems,
            quarantine_days: env.settings.quarantine_days(),
            exclusions: env.settings.exclusions().to_vec(),
            remembered: env.settings.remembered().to_vec(),
            confined: cfg!(debug_assertions)
                || std::env::var("LEANWIN_DEV").is_ok_and(|v| v == "1"),
        }
    }
}

impl Backend for RealBackend {
    fn overview(&self) -> Result<Overview, String> {
        Ok(self.overview_of(&self.env()?))
    }

    fn scan(&self) -> Result<ScanReport, String> {
        let env = self.env()?;
        lw_engine::scan_catalog(
            &self.catalog,
            &env,
            &lw_engine::ScanRequest::default(),
            now_filetime(),
        )
        .map_err(|e| e.to_string())
    }

    fn found(&self) -> Result<FoundReport, String> {
        let env = self.env()?;
        Ok(lw_engine::found_report(
            &self.catalog,
            &env,
            lw_engine::DEFAULT_MIN_BYTES,
        ))
    }

    fn plan(&self, rule_ids: &[String]) -> Result<Plan, String> {
        let env = self.env()?;
        let selection = Selection {
            rules: rule_ids.to_vec(),
            ..Selection::default()
        };
        lw_engine::build_plan(&self.catalog, &env, &selection, now_filetime())
            .map_err(|e| e.to_string())
    }

    fn plan_found(&self, paths: &[String]) -> Result<FoundPlan, String> {
        let env = self.env()?;
        lw_engine::plan_found(&self.catalog, &env, paths).map_err(|e| e.to_string())
    }

    fn plan_delete(&self, path: &str) -> Result<DeletePlan, String> {
        let env = self.env()?;
        lw_engine::plan_delete(&env, path).map_err(|e| e.to_string())
    }

    fn run(
        &self,
        job: RunJob,
        observer: &mut dyn FnMut(&Progress),
        cancel: &AtomicBool,
    ) -> Result<RunReport, String> {
        let env = self.env()?;
        match job {
            RunJob::Rules {
                plan,
                confirmed_large,
            } => {
                let mut runtime = self
                    .runtimes
                    .for_plan(&env, &plan)
                    .map_err(|e| e.to_string())?;
                runtime.confirm_large(&confirmed_large);
                lw_engine::run_observed(
                    &plan,
                    &runtime,
                    &|| lw_engine::running_programs(),
                    observer,
                    cancel,
                )
                .map_err(|e| e.to_string())
            }
            RunJob::Delete(plan) => {
                let runtime = self
                    .runtimes
                    .for_delete(&env, &plan)
                    .map_err(|e| e.to_string())?;
                lw_engine::run_delete(&plan, &runtime).map_err(|e| e.to_string())
            }
            RunJob::Found(plan) => {
                let runtime = self
                    .runtimes
                    .for_found(&env, &plan)
                    .map_err(|e| e.to_string())?;
                lw_engine::run_found(&plan, &runtime).map_err(|e| e.to_string())
            }
        }
    }

    fn library(&self) -> Result<Library, String> {
        let env = self.env()?;
        let runtime = self.runtimes.for_undo(&env).map_err(|e| e.to_string())?;
        let sessions = lw_engine::history(&runtime.journal_dir).map_err(|e| e.to_string())?;
        let waiting = lw_engine::waiting_items(&runtime.quarantine).map_err(|e| e.to_string())?;
        Ok(Library {
            sessions,
            waiting,
            retention_days: env.settings.quarantine_days(),
        })
    }

    fn restore(&self, session: &str, items: &[u64]) -> Result<Vec<RestoredItem>, String> {
        let env = self.env()?;
        let runtime = self.runtimes.for_undo(&env).map_err(|e| e.to_string())?;
        lw_engine::restore(&self.catalog, &env, &runtime, session, items).map_err(|e| match e {
            lw_engine::RestoreFailure::Request(r) => r.to_string(),
            lw_engine::RestoreFailure::Journal(io) => {
                format!("The journal could not be read: {io}")
            }
        })
    }

    fn purge(&self, scope: PurgeScope) -> Result<PurgeReport, String> {
        let env = self.env()?;
        let runtime = self.runtimes.for_undo(&env).map_err(|e| e.to_string())?;
        lw_engine::purge(&runtime, scope).map_err(|e| e.to_string())
    }

    fn free(&self, items: &[(String, u64)]) -> Result<PurgeReport, String> {
        let env = self.env()?;
        let runtime = self.runtimes.for_undo(&env).map_err(|e| e.to_string())?;
        lw_engine::purge_items(&runtime, items).map_err(|e| e.to_string())
    }

    fn analyze(
        &self,
        path: &str,
        observer: &mut dyn FnMut(&AnalyzeProgress),
        cancel: &AtomicBool,
    ) -> Result<Arc<Analysis>, String> {
        let protection = self.env()?.protected;
        let control = Control::new();
        let result = std::thread::scope(|scope| {
            let worker =
                scope.spawn(|| lw_engine::analyze(path, lw_engine::Options::default(), &control));
            while !worker.is_finished() {
                if cancel.load(Ordering::SeqCst) {
                    control.cancel();
                }
                observer(&AnalyzeProgress {
                    files: control.files(),
                    dirs: control.dirs(),
                    bytes: control.bytes(),
                    current: control.current(),
                });
                std::thread::sleep(Duration::from_millis(150));
            }
            worker.join()
        });
        match result {
            Ok(Ok(analysis)) => Ok(Arc::new(analysis.with_protection(protection))),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("The scan stopped unexpectedly.".to_string()),
        }
    }

    fn system(&self) -> Result<SystemView, String> {
        let report = lw_engine::system::report_this_pc()?;
        let env = self.env()?;
        let view = crate::system_view::build_view(
            &report,
            &self.catalog,
            &env.settings,
            lw_engine::is_elevated(),
        );
        *self
            .report
            .lock()
            .map_err(|_| "The report is unavailable.".to_string())? = Some(report);
        Ok(view)
    }

    fn start_system_cleanup(&self, action: SystemAction) -> Result<String, String> {
        use lw_engine::system_run::{HibernationChoice, Selection, StoreChoice, plan_system};
        let report = self
            .report
            .lock()
            .map_err(|_| "The report is unavailable.".to_string())?
            .clone()
            .ok_or_else(|| "Read the reports first (press r).".to_string())?;
        let mut selection = Selection::default();
        match action {
            SystemAction::StoreClean => selection.store = StoreChoice::Clean,
            SystemAction::StoreResetBase => selection.store = StoreChoice::ResetBase,
            SystemAction::OlderDrivers => selection.older_drivers = true,
            SystemAction::OldRestorePoints => selection.old_restore_points = true,
            SystemAction::HibernationReduced => selection.hibernation = HibernationChoice::Reduced,
            SystemAction::HibernationOff => selection.hibernation = HibernationChoice::Off,
            SystemAction::DeliveryOptimization => selection.delivery_optimization = true,
            SystemAction::AdminFiles(id) => selection.file_rules.push(id),
        }
        let plan = plan_system(&report, &selection);
        if plan.steps.is_empty() {
            return Err(plan.left_out.first().map_or_else(
                || "There is nothing to do.".to_string(),
                |l| format!("{}: {}", l.what, l.why),
            ));
        }
        let env = self.env()?;
        lw_engine::system_launch::launch(&plan.steps, &env, &self.catalog)
            .map(|_| {
                "The administrator window is opening. Follow it there; press r here afterwards."
                    .to_string()
            })
            .map_err(|e| e.to_string())
    }

    fn change(&self, change: SettingsChange) -> Result<Overview, String> {
        let mut guard = self.env.lock().map_err(|_| {
            "LeanWin's settings are unavailable (an earlier step failed).".to_string()
        })?;
        let settings = match change {
            SettingsChange::Mode { rule, mode } => {
                lw_engine::set_mode(&self.catalog, &guard, &rule, mode)
            }
            SettingsChange::OptIn { rule, on } => {
                lw_engine::set_unverified_optin(&self.catalog, &guard, &rule, on)
            }
            SettingsChange::Days(days) => lw_engine::set_quarantine_days(&guard, days),
            SettingsChange::Exclude(path) => lw_engine::add_exclusion(&guard, &path),
            SettingsChange::Remember(path) => {
                lw_engine::remember_found(&self.catalog, &guard, &path)
            }
            SettingsChange::Forget(path) => lw_engine::forget_found(&guard, &path),
        }
        .map_err(|e| e.to_string())?;
        let next = lw_engine::save_settings(&guard, settings).map_err(|e| e.to_string())?;
        *guard = next;
        Ok(self.overview_of(&guard))
    }
}
