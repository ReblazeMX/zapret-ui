use std::path::Path;

use tauri::AppHandle;

use crate::elevation::{self, HelperOp, OpCall};
use crate::error::AppResult;
use crate::{engine_settings, logging, service, strategies};

pub const REG_KEY: &str = "HKLM\\System\\CurrentControlSet\\Services\\zapret";

pub async fn install(
    app: &AppHandle,
    dir: &Path,
    strategy_file: &str,
    start: &str,
) -> AppResult<()> {
    let _ = engine_settings::ensure_user_lists(dir);
    let performance = crate::config::AppConfig::load();
    let vars = engine_settings::engine_vars(dir)?;
    let parsed = strategies::parse_strategy(dir, strategy_file, &vars)?;
    let name = strategy_file.trim_end_matches(".bat");

    logging::info(
        app,
        "service",
        format!("installing strategy '{name}' (start={start})"),
    );

    let ops = vec![
        OpCall::optional(HelperOp::ScStop {
            name: service::SERVICE_NAME.into(),
        }),
        OpCall::optional(HelperOp::ScDelete {
            name: service::SERVICE_NAME.into(),
        }),
        OpCall::optional(HelperOp::Taskkill {
            images: vec!["winws.exe".into(), "winws2.exe".into()],
        }),
        OpCall::new(HelperOp::NetshTimestamps),
        OpCall::new(HelperOp::ScCreate {
            name: service::SERVICE_NAME.into(),
            bin_path: parsed.bin_path.clone(),
            display_name: "zapret".into(),
            start: start.into(),
            description: "Zapret DPI bypass software".into(),
        }),
        OpCall::new(HelperOp::ScStart {
            name: service::SERVICE_NAME.into(),
        }),
        OpCall::new(HelperOp::RegWriteSz {
            key: REG_KEY.into(),
            value: service::STRATEGY_REG_VALUE.into(),
            data: name.to_string(),
        }),
        OpCall::optional(HelperOp::OptimizeWinws {
            priority: performance.perf_boost,
            p_cores_only: performance.perf_p_cores,
        }),
    ];

    elevation::run_transaction(app, ops, 180).await?;
    Ok(())
}

pub async fn disconnect(app: &AppHandle, remove_service: bool) -> AppResult<()> {
    let status = service::query_status()?;
    if !status.installed && !status.winws_running {
        return Ok(());
    }
    logging::info(app, "service", "disconnecting");
    let mut ops = vec![OpCall::optional(HelperOp::ScStop {
        name: service::SERVICE_NAME.into(),
    })];
    if remove_service {
        ops.push(OpCall::optional(HelperOp::ScDelete {
            name: service::SERVICE_NAME.into(),
        }));
    }
    ops.push(OpCall::optional(HelperOp::Taskkill {
        images: vec!["winws.exe".into(), "winws2.exe".into()],
    }));
    ops.push(OpCall::optional(HelperOp::ScStop {
        name: "WinDivert".into(),
    }));
    ops.push(OpCall::optional(HelperOp::ScStop {
        name: "WinDivert14".into(),
    }));
    elevation::run_transaction(app, ops, 120).await?;
    Ok(())
}

pub async fn remove_all(app: &AppHandle) -> AppResult<()> {
    logging::info(app, "service", "removing zapret and WinDivert services");
    let ops = vec![
        OpCall::optional(HelperOp::ScStop {
            name: service::SERVICE_NAME.into(),
        }),
        OpCall::optional(HelperOp::ScDelete {
            name: service::SERVICE_NAME.into(),
        }),
        OpCall::optional(HelperOp::Taskkill {
            images: vec!["winws.exe".into(), "winws2.exe".into()],
        }),
        OpCall::optional(HelperOp::ScStop {
            name: "WinDivert".into(),
        }),
        OpCall::optional(HelperOp::ScDelete {
            name: "WinDivert".into(),
        }),
        OpCall::optional(HelperOp::ScStop {
            name: "WinDivert14".into(),
        }),
        OpCall::optional(HelperOp::ScDelete {
            name: "WinDivert14".into(),
        }),
    ];
    elevation::run_transaction(app, ops, 120).await?;
    Ok(())
}

/// Stop the bypass so strategies can be tested. Returns the strategy that
/// should be restored afterwards, if the service was running.
pub async fn stop_for_test(app: &AppHandle) -> AppResult<Option<String>> {
    let status = service::query_status()?;
    if !status.winws_running && status.state != "RUNNING" {
        return Ok(None);
    }
    let previous = status.strategy.clone();
    let ops = vec![
        OpCall::optional(HelperOp::ScStop {
            name: service::SERVICE_NAME.into(),
        }),
        OpCall::optional(HelperOp::Taskkill {
            images: vec!["winws.exe".into(), "winws2.exe".into()],
        }),
        OpCall::optional(HelperOp::ScStop {
            name: "WinDivert".into(),
        }),
        OpCall::optional(HelperOp::ScStop {
            name: "WinDivert14".into(),
        }),
    ];
    elevation::run_transaction(app, ops, 120).await?;
    Ok(previous)
}
