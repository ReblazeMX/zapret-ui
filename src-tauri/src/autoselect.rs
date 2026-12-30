//! Centralized automatic strategy selection.
//!
//! Every auto-selection entry point (the "Auto" button, onboarding and the
//! watchdog auto-switch) goes through [`auto_connect`] below. Keeping the
//! ranking, the test sweep and the fallback in one module guarantees that all
//! of them pick strategies the same way.

use std::path::Path;

use tauri::{AppHandle, Emitter};

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::strategies;
use crate::tester::{self, TestCache};
use crate::{logging, service_ops};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bucket {
    WorkingFavorite,
    Working,
    UntestedFavorite,
    Untested,
    Failed,
}

impl Bucket {
    fn priority(self) -> u8 {
        match self {
            Bucket::WorkingFavorite => 0,
            Bucket::Working => 1,
            Bucket::UntestedFavorite => 2,
            Bucket::Untested => 3,
            Bucket::Failed => 4,
        }
    }
}

#[derive(Debug, Clone)]
struct Candidate {
    file: String,
    bucket: Bucket,
    /// Share of answered HTTPS targets from the cached test (0.0..=1.0).
    score: f64,
}

fn bucket_of(favorite: bool, passed: Option<bool>) -> Bucket {
    match (favorite, passed) {
        (_, Some(false)) => Bucket::Failed,
        (true, Some(true)) => Bucket::WorkingFavorite,
        (false, Some(true)) => Bucket::Working,
        (true, None) => Bucket::UntestedFavorite,
        (false, None) => Bucket::Untested,
    }
}

fn rank_candidates(candidates: &mut Vec<Candidate>) -> Vec<String> {
    candidates.sort_by(|a, b| {
        a.bucket
            .priority()
            .cmp(&b.bucket.priority())
            .then_with(|| {
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.file.cmp(&b.file))
    });
    candidates.drain(..).map(|c| c.file).collect()
}

/// Preference order for auto selection: cached working favorites, cached
/// working, untested favorites, untested, cached failed. Inside each bucket
/// the strategy with the better cached success ratio is tried first.
pub fn candidate_order(
    dir: &Path,
    list: &[strategies::Strategy],
    favorites: &[String],
    cache: &TestCache,
) -> Vec<String> {
    let mut candidates: Vec<Candidate> = list
        .iter()
        .map(|strategy| {
            let file = &strategy.file;
            let result = tester::cached_result(cache, dir, file);
            let favorite = favorites.contains(file);
            let score = result
                .map(|r| {
                    if r.url_total > 0 {
                        r.url_ok as f64 / r.url_total as f64
                    } else {
                        0.0
                    }
                })
                .unwrap_or(0.0);
            Candidate {
                bucket: bucket_of(favorite, result.map(|r| r.passed)),
                file: file.clone(),
                score,
            }
        })
        .collect();
    rank_candidates(&mut candidates)
}

async fn start_type_from_config(state: &AppState) -> String {
    if state.config.lock().await.service_auto_start {
        "auto".into()
    } else {
        "demand".into()
    }
}

async fn restore_previous(app: &AppHandle, state: &AppState, dir: &Path, previous: Option<&str>) {
    if let Some(prev) = previous {
        let start = start_type_from_config(state).await;
        let _ = service_ops::install(app, dir, &format!("{prev}.bat"), &start).await;
    }
}

/// The single entry point for automatic strategy selection.
///
/// Ranks candidates, tests them in that order and stops at the first working
/// one (the elevated helper breaks out of the sweep as soon as a strategy
/// passes). Installs the winner and records it in the config. If nothing
/// passes, the previously active strategy is restored and
/// `noWorkingStrategy` is returned.
pub async fn auto_connect(app: &AppHandle, state: &AppState, dir: &Path) -> AppResult<String> {
    let previous = service_ops::stop_for_test(app).await?;
    let list = strategies::list_strategies(dir)?;
    let favorites = state.config.lock().await.favorites.clone();
    let cache = tester::load_cache();
    let order = candidate_order(dir, &list, &favorites, &cache);
    logging::info(
        app,
        "autoselect",
        format!("candidate order: {}", order.join(", ")),
    );

    let results = match tester::run_tests(app, state, dir, &order, "auto-progress", 90, true).await
    {
        Ok(results) => results,
        Err(e) => {
            restore_previous(app, state, dir, previous.as_deref()).await;
            return Err(e);
        }
    };

    let winner = order
        .iter()
        .find(|file| results.iter().any(|r| &r.name == *file && r.passed));

    match winner {
        Some(file) => {
            let start = start_type_from_config(state).await;
            service_ops::install(app, dir, file, &start).await?;
            let mut config = state.config.lock().await;
            config.last_strategy = Some(file.clone());
            config.connected_since = Some(chrono::Utc::now().timestamp());
            let _ = config.save();
            drop(config);
            if results
                .iter()
                .any(|r| &r.name == file && r.dns_blocked)
            {
                let _ = app.emit("dns-warning", serde_json::json!({}));
            }
            logging::info(app, "autoselect", format!("selected strategy {file}"));
            Ok(file.clone())
        }
        None => {
            restore_previous(app, state, dir, previous.as_deref()).await;
            logging::warn(app, "autoselect", "no strategy passed the tests");
            Err(AppError::Op("noWorkingStrategy".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(file: &str, bucket: Bucket, score: f64) -> Candidate {
        Candidate {
            file: file.into(),
            bucket,
            score,
        }
    }

    #[test]
    fn working_strategies_are_tried_before_untested_and_failed() {
        let mut candidates = vec![
            candidate("untested", Bucket::Untested, 0.0),
            candidate("failed", Bucket::Failed, 0.9),
            candidate("work-low", Bucket::Working, 0.6),
            candidate("fav-work", Bucket::WorkingFavorite, 0.5),
            candidate("work-high", Bucket::Working, 0.75),
            candidate("fav-untested", Bucket::UntestedFavorite, 0.0),
        ];
        assert_eq!(
            rank_candidates(&mut candidates),
            vec![
                "fav-work",
                "work-high",
                "work-low",
                "fav-untested",
                "untested",
                "failed"
            ]
        );
    }

    #[test]
    fn bucket_mapping_distinguishes_favorites() {
        assert_eq!(bucket_of(true, Some(true)), Bucket::WorkingFavorite);
        assert_eq!(bucket_of(false, Some(true)), Bucket::Working);
        assert_eq!(bucket_of(true, None), Bucket::UntestedFavorite);
        assert_eq!(bucket_of(false, None), Bucket::Untested);
        assert_eq!(bucket_of(true, Some(false)), Bucket::Failed);
        assert_eq!(bucket_of(false, Some(false)), Bucket::Failed);
    }
}
