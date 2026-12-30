use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult};

pub const DEFAULT_PORT_RANGE: &str = "1024-65535";
pub const DISABLED_PORT: &str = "12";
pub const IPSET_NONE_MARKER: &str = "203.0.113.113/32";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameFilter {
    pub mode: String,
    pub tcp_range: String,
    pub udp_range: String,
}

impl Default for GameFilter {
    fn default() -> Self {
        Self {
            mode: "disabled".into(),
            tcp_range: DEFAULT_PORT_RANGE.into(),
            udp_range: DEFAULT_PORT_RANGE.into(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct EngineVars {
    pub game_filter: String,
    pub game_filter_tcp: String,
    pub game_filter_udp: String,
    pub youtube_ws_options: String,
    pub youtube_ws_profile: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSettings {
    pub game_filter: GameFilter,
    pub youtube_ws_mode: String,
    pub check_updates: bool,
    pub ipset_mode: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FakeFile {
    pub name: String,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveFakes {
    pub discord: Option<String>,
    pub game: Option<String>,
    pub available: Vec<FakeFile>,
}

pub fn validate_port_ranges(input: &str) -> AppResult<String> {
    let cleaned: String = input.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() {
        return Err(AppError::Op("empty port range".into()));
    }
    for item in cleaned.split(',') {
        let mut parts = item.split('-');
        let start_s = parts.next().unwrap_or("");
        let end_s = parts.next().unwrap_or(start_s);
        if parts.next().is_some() {
            return Err(AppError::Op(format!("invalid range item: {item}")));
        }
        if start_s.is_empty()
            || start_s.len() > 5
            || end_s.len() > 5
            || !start_s.chars().all(|c| c.is_ascii_digit())
            || !end_s.chars().all(|c| c.is_ascii_digit())
            || start_s.starts_with('0')
            || end_s.starts_with('0')
        {
            return Err(AppError::Op(format!("invalid range item: {item}")));
        }
        let start: u32 = start_s.parse().map_err(|_| AppError::Op(format!("invalid range item: {item}")))?;
        let end: u32 = end_s.parse().map_err(|_| AppError::Op(format!("invalid range item: {item}")))?;
        if start == 0 || end == 0 || start > 65535 || end > 65535 || start > end {
            return Err(AppError::Op(format!("invalid range item: {item}")));
        }
    }
    Ok(cleaned)
}

pub fn read_game_filter(dir: &Path) -> GameFilter {
    let mut gf = GameFilter::default();
    let path = dir.join("utils").join("game_filter.enabled");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return gf;
    };
    let mut tcp_candidate = String::new();
    let mut udp_candidate = String::new();
    for line in text.lines() {
        let line = line.trim();
        let (key, value) = match line.split_once('=') {
            Some((k, v)) => (k.trim().to_lowercase(), v.trim().to_string()),
            None => (line.to_lowercase(), String::new()),
        };
        match key.as_str() {
            "mode" => gf.mode = value.to_lowercase(),
            "all" => gf.mode = "all".into(),
            "tcp" => {
                if value.is_empty() {
                    gf.mode = "tcp".into();
                } else {
                    tcp_candidate = value;
                }
            }
            "udp" => {
                if value.is_empty() {
                    gf.mode = "udp".into();
                } else {
                    udp_candidate = value;
                }
            }
            _ => {}
        }
    }
    if let Ok(v) = validate_port_ranges(&tcp_candidate) {
        gf.tcp_range = v;
    }
    if let Ok(v) = validate_port_ranges(&udp_candidate) {
        gf.udp_range = v;
    }
    if !matches!(gf.mode.as_str(), "all" | "tcp" | "udp") {
        gf.mode = "disabled".into();
    }
    gf
}

pub fn write_game_filter(dir: &Path, gf: &GameFilter) -> AppResult<()> {
    if !matches!(gf.mode.as_str(), "disabled" | "all" | "tcp" | "udp") {
        return Err(AppError::Op(format!("invalid game filter mode: {}", gf.mode)));
    }
    let tcp = validate_port_ranges(&gf.tcp_range)?;
    let udp = validate_port_ranges(&gf.udp_range)?;
    let utils = dir.join("utils");
    std::fs::create_dir_all(&utils)?;
    std::fs::write(
        utils.join("game_filter.enabled"),
        format!("mode={}\ntcp={}\nudp={}\n", gf.mode, tcp, udp),
    )?;
    Ok(())
}

pub fn game_filter_vars(gf: &GameFilter) -> (String, String, String) {
    match gf.mode.as_str() {
        "all" => (gf.tcp_range.clone(), gf.tcp_range.clone(), gf.udp_range.clone()),
        "tcp" => (gf.tcp_range.clone(), gf.tcp_range.clone(), DISABLED_PORT.into()),
        "udp" => (gf.udp_range.clone(), DISABLED_PORT.into(), gf.udp_range.clone()),
        _ => (DISABLED_PORT.into(), DISABLED_PORT.into(), DISABLED_PORT.into()),
    }
}

pub fn read_youtube_ws_mode(dir: &Path) -> AppResult<String> {
    let path = dir.join("utils").join("youtube_ws.enabled");
    if !path.exists() {
        write_youtube_ws_mode(dir, "ws-disorder")?;
        return Ok("ws-disorder".into());
    }
    let text = std::fs::read_to_string(&path)?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(mode) = line.strip_prefix("mode=") {
            let mode = mode.trim().to_lowercase();
            if matches!(mode.as_str(), "disabled" | "ws-fake" | "ws-disorder" | "ws-disorder2") {
                return Ok(mode);
            }
        }
    }
    Ok("ws-disorder".into())
}

pub fn write_youtube_ws_mode(dir: &Path, mode: &str) -> AppResult<()> {
    if !matches!(mode, "disabled" | "ws-fake" | "ws-disorder" | "ws-disorder2") {
        return Err(AppError::Op(format!("invalid YouTube WS mode: {mode}")));
    }
    let utils = dir.join("utils");
    std::fs::create_dir_all(&utils)?;
    std::fs::write(utils.join("youtube_ws.enabled"), format!("mode={mode}\n"))?;
    Ok(())
}

pub fn youtube_ws_vars(mode: &str) -> (String, String) {
    let actions = match mode {
        "ws-fake" => "--lua-desync=fake:blob=gz:tcp_seq=-10000:tcp_ack=-66000:ip_id=zero:repeats=5 --lua-desync=multidisorder:pos=1,midsld:ip_id=zero",
        "ws-disorder" => "--lua-desync=multidisorder:pos=1,midsld-1:ip_id=zero",
        "ws-disorder2" => "--lua-desync=multidisorder:pos=1,sld+2,midsld+2,endhost-3:ip_id=zero",
        _ => return (String::new(), String::new()),
    };
    let extra = if mode == "ws-fake" { " --blob=gz:0x00000000" } else { "" };
    let options = format!(
        "--wf-tcp-empty=1 --ipcache-hostname=1 --lua-init=@\"..\\lua\\wssize-compensate.lua\" --lua-init=@\"..\\lua\\wssize-retry.lua\"{extra}"
    );
    let profile = format!(
        "--name=GooglevideoWS --filter-tcp=443 --hostlist-domains=googlevideo.com --payload=all --in-range=-s1 --lua-desync=wssize_first_retry --lua-desync=wssize_compensate --in-range=x --lua-desync=wssize:wsize=1:scale=1 --payload=tls_client_hello {actions} --new"
    );
    (options, profile)
}

pub fn read_engine_settings(dir: &Path) -> AppResult<EngineSettings> {
    let game_filter = read_game_filter(dir);
    let youtube_ws_mode = read_youtube_ws_mode(dir)?;
    let check_updates = dir.join("utils").join("check_updates.enabled").exists();
    let ipset_mode = read_ipset_mode(dir);
    Ok(EngineSettings {
        game_filter,
        youtube_ws_mode,
        check_updates,
        ipset_mode,
    })
}

pub fn engine_vars(dir: &Path) -> AppResult<EngineVars> {
    let gf = read_game_filter(dir);
    let (game_filter, game_filter_tcp, game_filter_udp) = game_filter_vars(&gf);
    let mode = read_youtube_ws_mode(dir)?;
    let (youtube_ws_options, youtube_ws_profile) = youtube_ws_vars(&mode);
    Ok(EngineVars {
        game_filter,
        game_filter_tcp,
        game_filter_udp,
        youtube_ws_options,
        youtube_ws_profile,
    })
}

pub fn set_check_updates(dir: &Path, enabled: bool) -> AppResult<()> {
    let path = dir.join("utils").join("check_updates.enabled");
    if enabled {
        std::fs::create_dir_all(dir.join("utils"))?;
        std::fs::write(path, "ENABLED\n")?;
    } else if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

pub fn read_ipset_mode(dir: &Path) -> String {
    let path = dir.join("lists").join("ipset-all.txt");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return "none".into();
    };
    if text.trim().is_empty() {
        return "any".into();
    }
    if text.contains(IPSET_NONE_MARKER) {
        return "none".into();
    }
    "loaded".into()
}

pub fn set_ipset_mode(dir: &Path, target: &str) -> AppResult<()> {
    let lists = dir.join("lists");
    std::fs::create_dir_all(&lists)?;
    let list_file = lists.join("ipset-all.txt");
    let backup_file = lists.join("ipset-all.txt.backup");
    let current = read_ipset_mode(dir);
    if current == target {
        return Ok(());
    }
    match target {
        "none" => {
            if list_file.exists() {
                if backup_file.exists() {
                    std::fs::remove_file(&backup_file)?;
                }
                std::fs::rename(&list_file, &backup_file)?;
            }
            std::fs::write(&list_file, format!("{IPSET_NONE_MARKER}\n"))?;
        }
        "any" => {
            std::fs::write(&list_file, "")?;
        }
        "loaded" => {
            if !backup_file.exists() {
                return Err(AppError::Op(
                    "no ipset-all.txt.backup to restore; update the IPSet list first".into(),
                ));
            }
            if list_file.exists() {
                std::fs::remove_file(&list_file)?;
            }
            std::fs::rename(&backup_file, &list_file)?;
        }
        _ => return Err(AppError::Op(format!("invalid ipset mode: {target}"))),
    }
    Ok(())
}

pub fn ensure_user_lists(dir: &Path) -> AppResult<()> {
    let lists = dir.join("lists");
    std::fs::create_dir_all(&lists)?;
    let files = [
        ("ipset-exclude-user.txt", format!("{IPSET_NONE_MARKER}\n")),
        (
            "list-general-user.txt",
            "# Never leave this file empty\ndomain.example.abc\n".to_string(),
        ),
        ("list-exclude-user.txt", "domain.example.abc\n".to_string()),
    ];
    for (name, content) in files {
        let path = lists.join(name);
        if !path.exists() {
            std::fs::write(path, content)?;
        }
    }
    Ok(())
}

fn sha256_file(path: &Path) -> AppResult<String> {
    let bytes = std::fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(format!("{:x}", hasher.finalize()))
}

pub fn list_active_fakes(dir: &Path) -> AppResult<ActiveFakes> {
    let bin = dir.join("bin");
    let mut available = Vec::new();
    let mut discord_hash = None;
    let mut game_hash = None;
    let discord_path = bin.join("ACTIVE_DISCORD_UDP.bin");
    let game_path = bin.join("ACTIVE_GAME_UDP.bin");
    if discord_path.exists() {
        discord_hash = Some(sha256_file(&discord_path)?);
    }
    if game_path.exists() {
        game_hash = Some(sha256_file(&game_path)?);
    }
    if bin.is_dir() {
        for entry in std::fs::read_dir(&bin)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if name.to_lowercase().ends_with(".bin") && !name.starts_with("ACTIVE_") {
                let sha256 = sha256_file(&entry.path())?;
                available.push(FakeFile {
                    name: name.trim_end_matches(".bin").to_string(),
                    sha256,
                });
            }
        }
    }
    available.sort_by(|a, b| a.name.cmp(&b.name));
    let find_name = |hash: &Option<String>| -> Option<String> {
        let h = hash.as_ref()?;
        available
            .iter()
            .find(|f| f.sha256.eq_ignore_ascii_case(h))
            .map(|f| f.name.clone())
    };
    Ok(ActiveFakes {
        discord: find_name(&discord_hash),
        game: find_name(&game_hash),
        available,
    })
}

pub fn replace_active_fake(dir: &Path, kind: &str, fake_name: &str) -> AppResult<()> {
    let bin = dir.join("bin");
    let target = match kind {
        "discord" => bin.join("ACTIVE_DISCORD_UDP.bin"),
        "game" => bin.join("ACTIVE_GAME_UDP.bin"),
        _ => return Err(AppError::Op(format!("invalid fake kind: {kind}"))),
    };
    let source = bin.join(format!("{fake_name}.bin"));
    if !source.is_file() {
        return Err(AppError::Op(format!("fake file not found: {}", source.display())));
    }
    if target.exists() {
        std::fs::remove_file(&target)?;
    }
    std::fs::copy(&source, &target)?;
    Ok(())
}

pub fn local_version(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("service.bat")).ok()?;
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("set \"LOCAL_VERSION=") {
            return Some(rest.trim_end_matches('"').to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_ranges_validation() {
        assert_eq!(validate_port_ranges("1024-65535").unwrap(), "1024-65535");
        assert_eq!(
            validate_port_ranges("1024-19344, 50000-50100").unwrap(),
            "1024-19344,50000-50100"
        );
        assert_eq!(validate_port_ranges("443").unwrap(), "443");
        assert!(validate_port_ranges("").is_err());
        assert!(validate_port_ranges("0-100").is_err());
        assert!(validate_port_ranges("100-50").is_err());
        assert!(validate_port_ranges("65536").is_err());
        assert!(validate_port_ranges("123456").is_err());
        assert!(validate_port_ranges("abc").is_err());
        assert!(validate_port_ranges("01-100").is_err());
    }

    #[test]
    fn game_filter_vars_match_service_bat() {
        let mut gf = GameFilter::default();
        assert_eq!(game_filter_vars(&gf), ("12".into(), "12".into(), "12".into()));
        gf.mode = "all".into();
        assert_eq!(
            game_filter_vars(&gf),
            ("1024-65535".into(), "1024-65535".into(), "1024-65535".into())
        );
        gf.mode = "tcp".into();
        assert_eq!(game_filter_vars(&gf).2, "12");
        gf.mode = "udp".into();
        assert_eq!(game_filter_vars(&gf).1, "12");
    }

    #[test]
    fn youtube_ws_vars_match_service_bat() {
        let (options, profile) = youtube_ws_vars("disabled");
        assert!(options.is_empty() && profile.is_empty());

        let (options, profile) = youtube_ws_vars("ws-disorder");
        assert!(options.starts_with("--wf-tcp-empty=1 --ipcache-hostname=1"));
        assert!(options.contains("wssize-compensate.lua"));
        assert!(options.contains("wssize-retry.lua"));
        assert!(profile.contains("--lua-desync=multidisorder:pos=1,midsld-1:ip_id=zero"));
        assert!(profile.ends_with("--new"));

        let (options, _) = youtube_ws_vars("ws-fake");
        assert!(options.ends_with("--blob=gz:0x00000000"));
    }

    #[test]
    fn ipset_mode_transitions() {
        let dir = std::env::temp_dir().join(format!("zapret-ui-ipset-{}", rand::random::<u32>()));
        std::fs::create_dir_all(dir.join("lists")).unwrap();
        let list = dir.join("lists").join("ipset-all.txt");
        let backup = dir.join("lists").join("ipset-all.txt.backup");

        std::fs::write(&list, "1.2.3.0/24\n").unwrap();
        assert_eq!(read_ipset_mode(&dir), "loaded");

        set_ipset_mode(&dir, "none").unwrap();
        assert_eq!(read_ipset_mode(&dir), "none");
        assert!(backup.exists());
        assert!(std::fs::read_to_string(&list).unwrap().contains(IPSET_NONE_MARKER));

        set_ipset_mode(&dir, "any").unwrap();
        assert_eq!(read_ipset_mode(&dir), "any");

        set_ipset_mode(&dir, "loaded").unwrap();
        assert_eq!(read_ipset_mode(&dir), "loaded");
        assert!(!backup.exists());
        assert_eq!(std::fs::read_to_string(&list).unwrap(), "1.2.3.0/24\n");

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn game_filter_file_roundtrip() {
        let dir = std::env::temp_dir().join(format!("zapret-ui-gf-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let gf = GameFilter {
            mode: "udp".into(),
            tcp_range: "1024-65535".into(),
            udp_range: "50000-50100".into(),
        };
        write_game_filter(&dir, &gf).unwrap();
        let text = std::fs::read_to_string(dir.join("utils").join("game_filter.enabled")).unwrap();
        assert_eq!(text, "mode=udp\ntcp=1024-65535\nudp=50000-50100\n");
        let read = read_game_filter(&dir);
        assert_eq!(read.mode, "udp");
        assert_eq!(read.udp_range, "50000-50100");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
