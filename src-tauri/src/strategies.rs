use std::path::Path;

use serde::Serialize;

use crate::engine_settings::EngineVars;
use crate::error::{AppError, AppResult};
use crate::paths;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Strategy {
    pub file: String,
    pub name: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ParsedStrategy {
    pub exe: String,
    pub cwd: String,
    pub args_raw: String,
    pub bin_path: String,
}

/// Strategies shipped by Zapret UI itself. They are written into the zapret
/// pack folder and refreshed from the templates embedded in the executable,
/// so updates of the pack or of Zapret UI cannot remove or corrupt them.
const UI_STRATEGIES: &[(&str, &str)] = &[
    (
        "Zapret UI++ (Новая стратегия).bat",
        include_str!("../templates/ui-general-plus.bat"),
    ),
    (
        "Zapret UI++ (YouTube).bat",
        include_str!("../templates/ui-youtube-plus.bat"),
    ),
    (
        "Zapret UI++ (Discord).bat",
        include_str!("../templates/ui-discord-plus.bat"),
    ),
];

/// Names used by older Zapret UI versions. Removed on sync so the pack never
/// contains both the old and the renamed copies.
const LEGACY_UI_STRATEGIES: &[&str] = &[
    "general (Zapret UI ++).bat",
    "general (Zapret UI ++ YouTube).bat",
    "general (Zapret UI ++ Discord).bat",
];

/// Create or refresh Zapret UI's own `++` strategies in the pack folder.
/// Returns Ok(()) when the folder does not exist yet.
pub fn ensure_ui_strategies(dir: &Path) -> AppResult<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for legacy in LEGACY_UI_STRATEGIES {
        let path = dir.join(legacy);
        if path.is_file() {
            let _ = std::fs::remove_file(path);
        }
    }
    for (name, content) in UI_STRATEGIES {
        let path = dir.join(name);
        let normalized = content.replace("\r\n", "\n").replace('\n', "\r\n");
        let up_to_date = std::fs::read_to_string(&path)
            .map(|text| text == normalized)
            .unwrap_or(false);
        if !up_to_date {
            std::fs::write(&path, normalized)?;
        }
    }
    Ok(())
}

fn natural_key(name: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    for c in name.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            if !digits.is_empty() {
                out.push_str(&format!("{:0>8}", digits));
                digits.clear();
            }
            out.push(c.to_ascii_lowercase());
        }
    }
    if !digits.is_empty() {
        out.push_str(&format!("{:0>8}", digits));
    }
    out
}

pub fn list_strategies(dir: &Path) -> AppResult<Vec<Strategy>> {
    let _ = ensure_ui_strategies(dir);
    let mut entries: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();
        if lower.ends_with(".bat") && !lower.starts_with("service") {
            entries.push(name);
        }
    }
    entries.sort_by(|a, b| natural_key(a).cmp(&natural_key(b)));
    Ok(entries
        .into_iter()
        .map(|file| {
            let name = file.trim_end_matches(".bat").to_string();
            let tags = parse_tags(&name);
            Strategy { file, name, tags }
        })
        .collect())
}

fn parse_tags(name: &str) -> Vec<String> {
    let mut tags = Vec::new();
    let mut rest = name;
    while let Some(open) = rest.find('(') {
        if let Some(close) = rest[open..].find(')') {
            let inner = &rest[open + 1..open + close];
            for token in inner.split_whitespace() {
                let t = token.trim_matches(|c: char| !c.is_alphanumeric()).to_uppercase();
                if !t.is_empty() && !tags.contains(&t) {
                    tags.push(t);
                }
            }
            rest = &rest[open + close + 1..];
        } else {
            break;
        }
    }
    tags
}

fn replace_insensitive(haystack: &str, needle: &str, replacement: &str) -> String {
    let lower = haystack.to_lowercase();
    let needle_lower = needle.to_lowercase();
    let mut result = String::new();
    let mut start = 0usize;
    while let Some(pos) = lower[start..].find(&needle_lower) {
        let abs = start + pos;
        result.push_str(&haystack[start..abs]);
        result.push_str(replacement);
        start = abs + needle.len();
    }
    result.push_str(&haystack[start..]);
    result
}

/// Mirrors the `:service_install` parsing loop of the original service.bat:
/// capture everything after `winws2.exe` in the `start` line, join `^`
/// continuations, substitute variables, prepend `--chdir`, escape quotes.
pub fn parse_strategy(dir: &Path, file: &str, vars: &EngineVars) -> AppResult<ParsedStrategy> {
    let bat_path = dir.join(file);
    let text = std::fs::read_to_string(&bat_path)
        .map_err(|e| AppError::Parse(format!("{}: {e}", bat_path.display())))?;

    let mut args = String::from("--chdir");
    let mut capture: u8 = 0;

    for raw_line in text.split('\n') {
        // `for /f "usebackq tokens=*"` in service.bat skips empty lines and
        // strips leading delimiters (spaces/tabs) before processing.
        let mut line = raw_line.trim_end_matches('\r').trim_start().to_string();
        if line.is_empty() {
            continue;
        }

        if capture == 0 {
            if line.len() >= 6 && line[..6].eq_ignore_ascii_case("start ") {
                let lower = line.to_lowercase();
                if let Some(pos) = lower.find("winws2.exe") {
                    line = line[pos + "winws2.exe".len()..].to_string();
                    // The start line quotes the exe path: `"...winws2.exe" --args`.
                    // Drop the closing quote so direct launches parse cleanly;
                    // the service path gets the same meaningful arguments.
                    if line.starts_with('"') {
                        line.remove(0);
                    }
                    capture = 1;
                }
            }
        }

        if capture == 1 {
            if line.ends_with('^') {
                line.pop();
            } else {
                capture = 2;
            }
            if line.starts_with(' ') {
                line.remove(0);
            }
            if line.ends_with(' ') {
                line.pop();
            }

            line = replace_insensitive(&line, "%BIN%", ".\\");
            line = replace_insensitive(&line, "%LISTS%", "..\\lists\\");
            line = replace_insensitive(&line, "%LUA%", "..\\lua\\");
            line = replace_insensitive(&line, "%GameFilter%", &vars.game_filter);
            line = replace_insensitive(&line, "%GameFilterTCP%", &vars.game_filter_tcp);
            line = replace_insensitive(&line, "%GameFilterUDP%", &vars.game_filter_udp);
            line = replace_insensitive(&line, "%YoutubeWSOptions%", &vars.youtube_ws_options);
            line = replace_insensitive(&line, "%YoutubeWSProfile%", &vars.youtube_ws_profile);

            args.push(' ');
            args.push_str(&line);
        }
    }

    if capture != 2 {
        return Err(AppError::Parse(format!(
            "could not read the winws2 command from {file}"
        )));
    }

    // NOTE: quotes are kept plain (not escaped to \"). The original service.bat
    // escapes them, but the current cygwin build of winws2 misparses \" in a
    // service binPath (the whole tail merges into one token -> exit 1067).
    // Plain quotes give winws2 the same argv as the standalone bat launch.
    let bin_dir = paths::with_trailing_sep(&dir.join("bin"));
    let bin_path = format!("\"{bin_dir}winws2.exe\" {args}");

    Ok(ParsedStrategy {
        exe: dir.join("bin").join("winws2.exe").to_string_lossy().to_string(),
        cwd: dir.join("bin").to_string_lossy().to_string(),
        args_raw: args,
        bin_path,
    })
}

/// Split a raw argument string into argv the way the Windows CRT does
/// (backslashes are literal unless they precede a double quote).
pub fn split_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut backslashes = 0usize;
    let mut has_token = false;

    for c in input.chars() {
        if c == '\\' {
            backslashes += 1;
            continue;
        }
        if c == '"' {
            current.push_str(&"\\".repeat(backslashes / 2));
            if backslashes % 2 == 1 {
                current.push('"');
            } else {
                in_quotes = !in_quotes;
            }
            backslashes = 0;
            has_token = true;
            continue;
        }
        if backslashes > 0 {
            current.push_str(&"\\".repeat(backslashes));
            backslashes = 0;
        }
        if c.is_whitespace() && !in_quotes {
            if has_token || !current.is_empty() {
                args.push(std::mem::take(&mut current));
                has_token = false;
            }
        } else {
            current.push(c);
            has_token = true;
        }
    }
    if backslashes > 0 {
        current.push_str(&"\\".repeat(backslashes));
    }
    if has_token || !current.is_empty() {
        args.push(current);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = "@echo off\r\nchcp 65001 > nul\r\ncd /d \"%~dp0\"\r\ncall service.bat load_game_filter\r\n\r\nset \"BIN=%~dp0bin\\\"\r\nset \"LISTS=%~dp0lists\\\"\r\nset \"LUA=%~dp0lua\\\"\r\ncd /d %BIN%\r\n\r\nstart \"zapret: %~n0\" /min \"%BIN%winws2.exe\" --wf-tcp-out=80,443,%GameFilterTCP% --wf-udp-out=443,%GameFilterUDP% %YoutubeWSOptions% ^\r\n\r\n--lua-init=@\"%LUA%blobs.lua\" ^\r\n--template=i ^\r\n--ipset-exclude=\"%LISTS%ipset-exclude.txt\" ^\r\n--new ^\r\n\r\n%YoutubeWSProfile% ^\r\n--name=\"Domain Quic\" ^\r\n--filter-udp=443 ^\r\n--hostlist=\"%LISTS%list-general.txt\" ^\r\n--payload=quic_initial ^\r\n--lua-desync=fake:blob=quic_google:repeats=6\r\n";

    fn vars() -> EngineVars {
        EngineVars {
            game_filter: "12".into(),
            game_filter_tcp: "12".into(),
            game_filter_udp: "12".into(),
            youtube_ws_options: "--wf-tcp-empty=1".into(),
            youtube_ws_profile: "--name=GooglevideoWS --new".into(),
        }
    }

    fn write_fixture(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("general (ALT).bat"), FIXTURE).unwrap();
    }

    #[test]
    fn parse_mirrors_service_bat() {
        let dir = std::env::temp_dir().join(format!("zapret-ui-test-{}", rand::random::<u32>()));
        write_fixture(&dir);
        let parsed = parse_strategy(&dir, "general (ALT).bat", &vars()).unwrap();

        assert!(parsed.args_raw.starts_with("--chdir --wf-tcp-out=80,443,12"));
        assert!(!parsed.args_raw.starts_with("--chdir \""));
        assert!(parsed.args_raw.contains("--wf-udp-out=443,12"));
        assert!(parsed.args_raw.contains("--wf-tcp-empty=1"));
        assert!(parsed.args_raw.contains("--name=GooglevideoWS --new"));
        assert!(parsed.args_raw.contains("--lua-init=@\"..\\lua\\blobs.lua\""));
        assert!(parsed.args_raw.contains("--ipset-exclude=\"..\\lists\\ipset-exclude.txt\""));
        assert!(parsed.args_raw.contains("--hostlist=\"..\\lists\\list-general.txt\""));
        assert!(!parsed.args_raw.contains('^'));
        assert!(!parsed.args_raw.contains("%BIN%"));
        assert!(!parsed.args_raw.contains("%LISTS%"));
        assert!(!parsed.args_raw.contains("%LUA%"));
        assert!(!parsed.args_raw.contains("%GameFilter"));
        assert!(!parsed.args_raw.contains("%YoutubeWS"));

        // quotes stay plain in binPath (cygwin winws2 misparses \" escapes)
        assert!(parsed.bin_path.contains("--lua-init=@\"..\\lua\\blobs.lua\""));
        assert!(!parsed.bin_path.contains("\\\""));

        // binPath format: "\"<dir>\bin\winws2.exe\" <args>"
        assert!(parsed.bin_path.starts_with('"'));
        assert!(parsed.bin_path.contains("\\bin\\winws2.exe\" --chdir "));
        assert!(parsed.bin_path.ends_with(&parsed.args_raw));

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn parse_fails_without_start_line() {
        let dir = std::env::temp_dir().join(format!("zapret-ui-test-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bad.bat"), "@echo off\r\necho hello\r\n").unwrap();
        assert!(parse_strategy(&dir, "bad.bat", &vars()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn split_args_handles_quotes_and_backslashes() {
        let args = split_args("--chdir --lua-init=@\"..\\lua\\blobs.lua\" --name=\"Domain Quic\" --filter-udp=443");
        assert_eq!(
            args,
            vec![
                "--chdir",
                "--lua-init=@..\\lua\\blobs.lua",
                "--name=Domain Quic",
                "--filter-udp=443"
            ]
        );
    }

    #[test]
    fn tags_from_name() {
        let tags = parse_tags("general (FAKE TLS AUTO ALT2)");
        assert_eq!(tags, vec!["FAKE", "TLS", "AUTO", "ALT2"]);
        assert!(parse_tags("general").is_empty());
    }

    #[test]
    fn natural_sort_key() {
        assert!(natural_key("general (ALT2).bat") < natural_key("general (ALT10).bat"));
    }

    #[test]
    fn ui_plus_strategies_are_created_and_valid() {
        let dir = std::env::temp_dir().join(format!("zapret-ui-test-{}", rand::random::<u32>()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        ensure_ui_strategies(&dir).unwrap();
        let vars = vars();
        let list = list_strategies(&dir).unwrap();
        let ui: Vec<_> = list
            .iter()
            .filter(|s| s.file.starts_with("Zapret UI++"))
            .collect();
        assert_eq!(ui.len(), 3, "UI strategies: {:?}", list.iter().map(|s| &s.file).collect::<Vec<_>>());
        for strategy in &ui {
            let parsed = parse_strategy(&dir, &strategy.file, &vars).unwrap();
            assert!(parsed.args_raw.starts_with("--chdir"));
            assert!(!parsed.args_raw.contains('%'), "{}: unsubstituted variable", strategy.file);
            assert!(!parsed.args_raw.contains('^'), "{}: leftover continuation", strategy.file);
            assert!(parsed.bin_path.contains("winws2.exe\""));
        }
        // Old names from previous versions are removed, and a deleted managed
        // strategy is restored on the next sync.
        std::fs::write(dir.join("general (Zapret UI ++).bat"), "legacy").unwrap();
        std::fs::remove_file(dir.join("Zapret UI++ (YouTube).bat")).unwrap();
        ensure_ui_strategies(&dir).unwrap();
        assert!(!dir.join("general (Zapret UI ++).bat").exists());
        assert!(dir.join("Zapret UI++ (YouTube).bat").is_file());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // Compatibility check against a real zapret-discord-youtube checkout:
    // ZAPRET_REF_DIR=<repo root> cargo test -- --ignored parse_real_repo_bats
    #[test]
    #[ignore]
    fn parse_real_repo_bats() {
        let Ok(dir) = std::env::var("ZAPRET_REF_DIR") else {
            eprintln!("ZAPRET_REF_DIR not set, skipping");
            return;
        };
        let dir = Path::new(&dir);
        let (options, profile) = crate::engine_settings::youtube_ws_vars("ws-disorder");
        let vars = EngineVars {
            game_filter: "12".into(),
            game_filter_tcp: "12".into(),
            game_filter_udp: "12".into(),
            youtube_ws_options: options,
            youtube_ws_profile: profile,
        };
        let mut count = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if !lower.ends_with(".bat") || lower.starts_with("service") {
                continue;
            }
            let parsed = parse_strategy(dir, &name, &vars)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(parsed.bin_path.contains("winws2.exe\" --chdir"), "{name}");
            assert!(!parsed.args_raw.contains("--chdir \""), "{name}: stray quote");
            assert!(!parsed.args_raw.contains('%'), "{name}: unsubstituted variable");
            assert!(!parsed.args_raw.contains('^'), "{name}: leftover continuation");
            count += 1;
        }
        assert!(count >= 20, "expected all strategies, got {count}");
        eprintln!("parsed {count} real strategies OK");
    }

    // Dump TestEntry JSON for manual helper verification:
    // ZAPRET_REF_DIR=<pack root> cargo test -- --ignored dump_test_entries
    #[test]
    #[ignore]
    fn dump_test_entries() {
        let Ok(dir) = std::env::var("ZAPRET_REF_DIR") else {
            return;
        };
        let dir = Path::new(&dir);
        let vars = crate::engine_settings::engine_vars(dir).unwrap();
        let list = list_strategies(dir).unwrap();
        let entries: Vec<serde_json::Value> = list
            .iter()
            .filter_map(|s| {
                parse_strategy(dir, &s.file, &vars).ok().map(|p| {
                    serde_json::json!({
                        "name": s.file,
                        "exe": p.exe,
                        "args": split_args(&p.args_raw),
                        "cwd": p.cwd,
                    })
                })
            })
            .collect();
        let out = std::env::temp_dir().join("zapret-diag").join("entries.json");
        std::fs::create_dir_all(out.parent().unwrap()).unwrap();
        std::fs::write(&out, serde_json::to_vec_pretty(&entries).unwrap()).unwrap();
        eprintln!("dumped {} entries to {}", entries.len(), out.display());
    }
}
