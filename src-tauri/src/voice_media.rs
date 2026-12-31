//! Real Discord voice media check.
//!
//! IP Discovery only proves that the voice handshake reaches a server. To
//! verify that sound is actually being transmitted we read Discord's own RTC
//! statistics from its WebRTC logs: `Outbound audio stats` counts real audio
//! packets sent by the client, while `Transport stats` counts packets/bytes
//! sent and received over the voice transport.
//!
//! Discord refreshes these counters about every 10 seconds while a voice
//! connection is active. A green result therefore requires two consecutive
//! fresh samples where:
//!   * outgoing audio packets increased;
//!   * outgoing transport bytes increased;
//!   * incoming transport bytes increased.
//!
//! No active call means "not checked" (grey), not a misleading green or red.
//! The check needs no login, no UAC and no extra network traffic.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{Local, NaiveDateTime, TimeZone};
use serde::Serialize;

const MAX_LOG_AGE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const TAIL_BYTES: u64 = 512 * 1024;
/// Discord logs transport stats every 10 seconds. A sample older than this
/// means there is no live call to judge.
const SAMPLE_TTL_MS: i64 = 35_000;
/// Consecutive stats lines used for the "is the counter moving" comparison.
const SAMPLE_PAIR_GAP_MS: i64 = 60_000;
/// How long a connection attempt may stay in CONNECTING before it is treated
/// as failed. Discord usually connects in well under a second.
const CONNECT_TIMEOUT_MS: i64 = 12_000;
/// RTC state transitions are only used when they are recent.
const STATE_TTL_MS: i64 = 90_000;
/// Samples further apart than this belong to different voice sessions.
const SESSION_GAP_MS: i64 = 45_000;
/// How long a failed/successful last attempt stays visible after the call
/// ended. This is what makes short calls that fail after one stats sample
/// (the common "RTC connected, then drops" case) show up as red.
const LAST_FAILURE_TTL_MS: i64 = 60 * 60 * 1000;
const LAST_SUCCESS_TTL_MS: i64 = 15 * 60 * 1000;
const LAST_NEUTRAL_TTL_MS: i64 = 30 * 60 * 1000;

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VoiceMedia {
    /// `Some(true)` = actual audio packets are moving; `Some(false)` = voice
    /// connection is active but media is not reaching the other side;
    /// `None` = no active call / not enough fresh data.
    pub status: Option<bool>,
    /// Machine-readable reason used for the UI tooltip/logging.
    pub reason: String,
    pub audio_packets_sent: u64,
    pub audio_packets_failed: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    pub rtt_ms: Option<u32>,
    /// Age of the newest Transport stats sample.
    pub sample_age_ms: Option<i64>,
}

#[derive(Debug, Clone)]
struct AudioSample {
    ts_ms: i64,
    packets_sent: u64,
    packets_failed: u64,
}

#[derive(Debug, Clone)]
struct TransportSample {
    ts_ms: i64,
    packets_sent: u64,
    packets_received: u64,
    bytes_sent: u64,
    bytes_received: u64,
    rtt_ms: Option<u32>,
}

#[derive(Debug, Clone)]
struct StateSample {
    ts_ms: i64,
    state: String,
}

#[derive(Debug, Default)]
struct MediaInputs {
    audio: Vec<AudioSample>,
    transport: Vec<TransportSample>,
    states: Vec<StateSample>,
    has_logs: bool,
}

fn log_dirs() -> Vec<PathBuf> {
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return Vec::new();
    };
    let base = PathBuf::from(appdata);
    [
        "discord",
        "discordptb",
        "discordcanary",
        "Vesktop",
        "vencord",
    ]
    .iter()
    .map(|name| base.join(name).join("logs"))
    .collect()
}

fn recent_logs(dir: &Path, renderer: bool, take: usize) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let now = SystemTime::now();
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if renderer {
                name.starts_with("renderer_js")
            } else {
                name.contains("webrtc")
            }
        })
        .filter_map(|entry| {
            let modified = entry.metadata().ok()?.modified().ok()?;
            now.duration_since(modified)
                .ok()
                .filter(|age| *age <= MAX_LOG_AGE)
                .map(|_| (modified, entry.path()))
        })
        .collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    files.into_iter().take(take).map(|(_, path)| path).collect()
}

fn read_tail(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES))).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn parse_timestamp(line: &str) -> Option<i64> {
    let rest = line.strip_prefix('[')?;
    let end = rest.find(']')?;
    let naive = NaiveDateTime::parse_from_str(&rest[..end], "%Y-%m-%d %H:%M:%S%.f").ok()?;
    Local
        .from_local_datetime(&naive)
        .earliest()
        .map(|value| value.timestamp_millis())
}

fn number_after(text: &str, label: &str) -> Option<u64> {
    let start = text.find(label)? + label.len();
    let digits: String = text[start..]
        .trim_start()
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

/// Find a number that follows `label` after an anchor on the same line. This
/// disambiguates the two `received:` fields in Discord's Transport stats:
/// `packets sent: N, received: M, bytes sent: A, received: B`.
fn number_after_anchor(text: &str, anchor: &str, label: &str) -> Option<u64> {
    let start = text.find(anchor)? + anchor.len();
    number_after(&text[start..], label)
}

fn parse_audio_sample(line: &str, ts_ms: i64) -> Option<AudioSample> {
    Some(AudioSample {
        ts_ms,
        packets_sent: number_after(line, "packets sent: ")?,
        packets_failed: number_after(line, "packets failed to send: ").unwrap_or(0),
    })
}

fn parse_transport_sample(line: &str, ts_ms: i64) -> Option<TransportSample> {
    Some(TransportSample {
        ts_ms,
        packets_sent: number_after(line, "packets sent: ")?,
        packets_received: number_after_anchor(line, "packets sent: ", "received: ")?,
        bytes_sent: number_after(line, "bytes sent: ")?,
        bytes_received: number_after_anchor(line, "bytes sent: ", "received: ")?,
        rtt_ms: number_after(line, "rtt: ").map(|value| value as u32),
    })
}

fn parse_rtc_state(line: &str) -> Option<String> {
    let rest = line.split_once("RTC connection state: ")?.1;
    let current = rest.rsplit("=>").next()?.trim();
    let state = current
        .split_whitespace()
        .next()?
        .trim_end_matches(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'));
    (!state.is_empty()).then(|| state.to_string())
}

fn load_inputs() -> MediaInputs {
    let mut seen_files = HashSet::new();
    let mut inputs = MediaInputs::default();
    let mut webrtc_files = Vec::new();
    let mut renderer_files = Vec::new();
    for dir in log_dirs() {
        webrtc_files.extend(recent_logs(&dir, false, 3));
        renderer_files.extend(recent_logs(&dir, true, 2));
    }
    inputs.has_logs = !webrtc_files.is_empty() || !renderer_files.is_empty();

    for file in webrtc_files {
        if !seen_files.insert(file.clone()) {
            continue;
        }
        let Some(text) = read_tail(&file) else {
            continue;
        };
        for line in text.lines() {
            let Some(ts_ms) = parse_timestamp(line) else {
                continue;
            };
            if line.contains("Outbound audio stats") {
                if let Some(sample) = parse_audio_sample(line, ts_ms) {
                    inputs.audio.push(sample);
                }
            } else if line.contains("Transport stats") {
                if let Some(sample) = parse_transport_sample(line, ts_ms) {
                    inputs.transport.push(sample);
                }
            }
        }
    }
    for file in renderer_files {
        if !seen_files.insert(file.clone()) {
            continue;
        }
        let Some(text) = read_tail(&file) else {
            continue;
        };
        for line in text.lines() {
            if !line.contains("RTC connection state: ") {
                continue;
            }
            let Some(ts_ms) = parse_timestamp(line) else {
                continue;
            };
            if let Some(state) = parse_rtc_state(line) {
                inputs.states.push(StateSample { ts_ms, state });
            }
        }
    }
    inputs.audio.sort_by_key(|sample| sample.ts_ms);
    inputs.transport.sort_by_key(|sample| sample.ts_ms);
    inputs.states.sort_by_key(|sample| sample.ts_ms);
    inputs
}

fn evaluate(now_ms: i64, inputs: &MediaInputs) -> VoiceMedia {
    let mut result = VoiceMedia {
        reason: "no_call".into(),
        ..VoiceMedia::default()
    };
    let latest_transport = inputs.transport.last();
    if let Some(sample) = latest_transport {
        result.audio_packets_sent = inputs
            .audio
            .last()
            .map(|audio| audio.packets_sent)
            .unwrap_or(0);
        result.audio_packets_failed = inputs
            .audio
            .last()
            .map(|audio| audio.packets_failed)
            .unwrap_or(0);
        result.bytes_sent = sample.bytes_sent;
        result.bytes_received = sample.bytes_received;
        result.rtt_ms = sample.rtt_ms;
        result.sample_age_ms = Some((now_ms - sample.ts_ms).max(0));
    }
    if !inputs.has_logs {
        result.reason = "no_logs".into();
        return result;
    }

    let recent_state = inputs
        .states
        .last()
        .filter(|sample| sample.ts_ms <= now_ms && now_ms - sample.ts_ms <= STATE_TTL_MS);
    if let Some(state) = recent_state {
        match state.state.as_str() {
            "RTC_CONNECTING" | "CONNECTING" | "AUTHENTICATING" => {
                if now_ms - state.ts_ms > CONNECT_TIMEOUT_MS {
                    result.status = Some(false);
                    result.reason = "not_connected".into();
                } else {
                    result.reason = "connecting".into();
                }
                return result;
            }
            "RTC_DISCONNECTED" | "DISCONNECTED" => {
                if !apply_last_attempt(now_ms, inputs, &mut result) {
                    result.reason = "no_call".into();
                }
                return result;
            }
            _ => {}
        }
    }

    let Some(latest_transport) = latest_transport else {
        result.reason = if recent_state.is_some_and(|state| state.state == "RTC_CONNECTED") {
            "waiting_for_media".into()
        } else {
            "no_call".into()
        };
        return result;
    };
    if now_ms - latest_transport.ts_ms > SAMPLE_TTL_MS {
        if recent_state.is_some_and(|state| state.state == "RTC_CONNECTED") {
            result.reason = "waiting_for_media".into();
        } else if !apply_last_attempt(now_ms, inputs, &mut result) {
            result.reason = "no_call".into();
        }
        return result;
    }

    let previous_transport = inputs.transport.len().checked_sub(2).and_then(|index| {
        inputs
            .transport
            .get(index)
            .filter(|sample| latest_transport.ts_ms - sample.ts_ms <= SAMPLE_PAIR_GAP_MS)
    });
    let (Some(previous_transport), Some(latest_audio), Some(previous_audio)) = (
        previous_transport,
        inputs.audio.last(),
        inputs.audio.len().checked_sub(2).and_then(|index| {
            inputs
                .audio
                .get(index)
                .filter(|sample| {
                    inputs
                        .audio
                        .last()
                        .is_some_and(|latest| latest.ts_ms - sample.ts_ms <= SAMPLE_PAIR_GAP_MS)
                })
        }),
    ) else {
        result.reason = "waiting_for_media".into();
        return result;
    };

    // The two samples must describe the same fresh session, not values from
    // an older call that happened before Discord restarted.
    if latest_transport.ts_ms - previous_transport.ts_ms > SAMPLE_PAIR_GAP_MS
        || latest_audio.ts_ms - previous_audio.ts_ms > SAMPLE_PAIR_GAP_MS
    {
        result.reason = "waiting_for_media".into();
        return result;
    }

    let audio_flowing = latest_audio.packets_sent > previous_audio.packets_sent;
    if !audio_flowing {
        if latest_audio.packets_failed > previous_audio.packets_failed {
            result.status = Some(false);
            result.reason = "media_errors".into();
        } else {
            result.reason = "waiting_for_audio".into();
        }
        return result;
    }

    let outbound_ok =
        latest_transport.bytes_sent > previous_transport.bytes_sent && latest_transport.packets_sent > previous_transport.packets_sent;
    let inbound_ok = latest_transport.bytes_received > previous_transport.bytes_received
        && latest_transport.packets_received > previous_transport.packets_received;
    if outbound_ok && inbound_ok {
        result.status = Some(true);
        result.reason = "media_ok".into();
    } else {
        result.status = Some(false);
        result.reason = "media_stalled".into();
    }
    result
}

/// Evaluate the most recent voice session even after it has ended.
///
/// Discord only logs RTC stats about every 10 seconds. A call that connects
/// and drops after 2 seconds therefore produces just one sample. Waiting for
/// a second sample would leave the badge grey and hide exactly the failure
/// the user is trying to diagnose. A completed short session is judged from
/// its available sample(s): outgoing audio with zero incoming transport is a
/// failed call.
fn apply_last_attempt(now_ms: i64, inputs: &MediaInputs, result: &mut VoiceMedia) -> bool {
    let Some(latest_transport) = inputs.transport.last() else {
        return false;
    };
    let age = now_ms - latest_transport.ts_ms;
    if age < 0 || age > LAST_FAILURE_TTL_MS {
        return false;
    }

    let mut session_start = inputs.transport.len() - 1;
    while session_start > 0
        && inputs.transport[session_start].ts_ms - inputs.transport[session_start - 1].ts_ms
            <= SESSION_GAP_MS
    {
        session_start -= 1;
    }
    let session = &inputs.transport[session_start..];
    let session_first_ts = session[0].ts_ms;
    let session_last_ts = latest_transport.ts_ms;
    let session_audio: Vec<&AudioSample> = inputs
        .audio
        .iter()
        .filter(|sample| {
            sample.ts_ms + 1_000 >= session_first_ts && sample.ts_ms <= session_last_ts + 1_000
        })
        .collect();
    let Some(latest_audio) = session_audio.last().copied() else {
        if age > LAST_NEUTRAL_TTL_MS {
            return false;
        }
        result.status = None;
        result.reason = "last_call_no_audio".into();
        return true;
    };
    result.audio_packets_sent = latest_audio.packets_sent;
    result.audio_packets_failed = latest_audio.packets_failed;

    let (status, reason) = if session.len() >= 2 && session_audio.len() >= 2 {
        let latest_t = session.last().expect("session has at least two samples");
        let previous_t = &session[session.len() - 2];
        let latest_a = session_audio[session_audio.len() - 1];
        let previous_a = session_audio[session_audio.len() - 2];
        if latest_t.ts_ms - previous_t.ts_ms > SAMPLE_PAIR_GAP_MS
            || latest_a.ts_ms - previous_a.ts_ms > SAMPLE_PAIR_GAP_MS
        {
            if latest_a.packets_sent > 0
                && latest_t.bytes_received > 0
                && latest_t.packets_received > 0
            {
                (Some(true), "last_call_ok")
            } else if latest_a.packets_sent > 0 {
                (Some(false), "last_call_failed")
            } else {
                (None, "last_call_no_audio")
            }
        } else if latest_a.packets_sent > previous_a.packets_sent {
            let outbound_ok = latest_t.bytes_sent > previous_t.bytes_sent
                && latest_t.packets_sent > previous_t.packets_sent;
            let inbound_ok = latest_t.bytes_received > previous_t.bytes_received
                && latest_t.packets_received > previous_t.packets_received;
            if outbound_ok && inbound_ok {
                (Some(true), "last_call_ok")
            } else {
                (Some(false), "last_call_failed")
            }
        } else if latest_a.packets_failed > previous_a.packets_failed {
            (Some(false), "last_call_failed")
        } else {
            (None, "last_call_no_audio")
        }
    } else if latest_audio.packets_sent > 0 {
        if latest_transport.bytes_received > 0 && latest_transport.packets_received > 0 {
            (Some(true), "last_call_ok")
        } else {
            (Some(false), "last_call_failed")
        }
    } else {
        (None, "last_call_no_audio")
    };

    let ttl = match status {
        Some(true) => LAST_SUCCESS_TTL_MS,
        Some(false) => LAST_FAILURE_TTL_MS,
        None => LAST_NEUTRAL_TTL_MS,
    };
    if age > ttl {
        return false;
    }
    result.status = status;
    result.reason = reason.into();
    true
}

/// Check actual Discord voice media transmission from the client's own logs.
pub async fn check_voice_media() -> VoiceMedia {
    let inputs = tokio::task::spawn_blocking(load_inputs).await.unwrap_or_default();
    evaluate(chrono::Utc::now().timestamp_millis(), &inputs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(ts_ms: i64, packets_sent: u64, packets_failed: u64) -> AudioSample {
        AudioSample {
            ts_ms,
            packets_sent,
            packets_failed,
        }
    }

    fn transport(
        ts_ms: i64,
        packets_sent: u64,
        packets_received: u64,
        bytes_sent: u64,
        bytes_received: u64,
    ) -> TransportSample {
        TransportSample {
            ts_ms,
            packets_sent,
            packets_received,
            bytes_sent,
            bytes_received,
            rtt_ms: Some(43),
        }
    }

    fn inputs(audio: Vec<AudioSample>, transport: Vec<TransportSample>) -> MediaInputs {
        MediaInputs {
            audio,
            transport,
            states: Vec::new(),
            has_logs: true,
        }
    }

    #[test]
    fn parses_audio_and_transport_counters() {
        let audio_line = "[2026-12-31 16:06:40.474] (connection.cpp:1399): [default] Outbound audio stats for user: 1, audio ssrc: 1061791955, packets sent: 2727, packets skipped: 7215, packets failed to send: 0, packets lost: 0, target bitrate: 64000";
        let ts = parse_timestamp(audio_line).unwrap();
        let parsed = parse_audio_sample(audio_line, ts).unwrap();
        assert_eq!(parsed.packets_sent, 2727);
        assert_eq!(parsed.packets_failed, 0);

        let transport_line = "[2026-12-31 16:06:40.475] (connection.cpp:1590): [default] Transport stats for user: 1, rtt: 43 [ms], available bitrate: 10000000 [bps], outbound estimate: 10000000 [bps], remb: 0 [bps], inbound estimate: 0 [bps], ssrcs: 1061791955: {seq: 30693, tseq: -1},  packets sent: 2772, received: 210, bytes sent: 130745, received: 17916";
        let parsed = parse_transport_sample(transport_line, ts).unwrap();
        assert_eq!(parsed.packets_sent, 2772);
        assert_eq!(parsed.packets_received, 210);
        assert_eq!(parsed.bytes_sent, 130745);
        assert_eq!(parsed.bytes_received, 17916);
        assert_eq!(parsed.rtt_ms, Some(43));
    }

    #[test]
    fn parses_current_rtc_state() {
        let line = "[2026-12-31 16:06:55.104] [info] [RTCConnection(1, default)] RTC connection state: RTC_CONNECTED => RTC_DISCONNECTED";
        assert_eq!(parse_rtc_state(line).as_deref(), Some("RTC_DISCONNECTED"));
        let line = "[2026-12-31 16:06:50.000] [info] [RTCConnection(1, default)] RTC connection state: AUTHENTICATING => RTC_CONNECTING";
        assert_eq!(parse_rtc_state(line).as_deref(), Some("RTC_CONNECTING"));
    }

    #[test]
    fn media_requires_moving_audio_and_two_way_transport() {
        let now = 1_000_000;
        let ready = inputs(
            vec![audio(970_000, 100, 0), audio(990_000, 180, 0)],
            vec![
                transport(970_000, 100, 100, 10_000, 5_000),
                transport(990_000, 150, 120, 14_000, 6_000),
            ],
        );
        let result = evaluate(now, &ready);
        assert_eq!(result.status, Some(true));
        assert_eq!(result.reason, "media_ok");
        assert_eq!(result.audio_packets_sent, 180);
        assert_eq!(result.sample_age_ms, Some(10_000));
    }

    #[test]
    fn silent_call_is_not_reported_as_working_audio() {
        let now = 1_000_000;
        let muted = inputs(
            vec![audio(970_000, 100, 0), audio(990_000, 100, 0)],
            vec![
                transport(970_000, 100, 100, 10_000, 5_000),
                transport(990_000, 100, 100, 10_000, 5_000),
            ],
        );
        let result = evaluate(now, &muted);
        assert_eq!(result.status, None);
        assert_eq!(result.reason, "waiting_for_audio");
    }

    #[test]
    fn outgoing_audio_without_incoming_transport_is_red() {
        let now = 1_000_000;
        let one_way = inputs(
            vec![audio(970_000, 100, 0), audio(990_000, 180, 0)],
            vec![
                transport(970_000, 100, 100, 10_000, 5_000),
                transport(990_000, 150, 100, 14_000, 5_000),
            ],
        );
        let result = evaluate(now, &one_way);
        assert_eq!(result.status, Some(false));
        assert_eq!(result.reason, "media_stalled");
    }

    #[test]
    fn failed_connection_attempt_is_red() {
        let now = 1_000_000;
        let mut state = inputs(Vec::new(), Vec::new());
        state.states.push(StateSample {
            ts_ms: now - 20_000,
            state: "RTC_CONNECTING".into(),
        });
        let result = evaluate(now, &state);
        assert_eq!(result.status, Some(false));
        assert_eq!(result.reason, "not_connected");
    }

    #[test]
    fn no_recent_call_is_unknown() {
        let now = 1_000_000;
        let old = inputs(
            vec![audio(0, 100, 0), audio(10_000, 180, 0)],
            vec![
                transport(0, 100, 100, 10_000, 5_000),
                transport(10_000, 150, 120, 14_000, 6_000),
            ],
        );
        let result = evaluate(now, &old);
        assert_eq!(result.status, None);
        assert_eq!(result.reason, "no_call");
    }

    #[test]
    fn short_call_with_one_sided_audio_is_red_after_disconnect() {
        let now = 1_000_000;
        let short = inputs(
            vec![audio(900_000, 23, 0)],
            vec![transport(900_000, 23, 0, 1069, 0)],
        );
        let result = evaluate(now, &short);
        assert_eq!(result.status, Some(false));
        assert_eq!(result.reason, "last_call_failed");
    }

    #[test]
    fn short_call_with_answered_transport_is_green() {
        let now = 1_000_000;
        let short = inputs(
            vec![audio(900_000, 23, 0)],
            vec![transport(900_000, 23, 12, 1069, 840)],
        );
        let result = evaluate(now, &short);
        assert_eq!(result.status, Some(true));
        assert_eq!(result.reason, "last_call_ok");
    }

    #[test]
    fn last_failed_attempt_eventually_expires() {
        let now = 10_000_000;
        let old = inputs(
            vec![audio(900_000, 23, 0)],
            vec![transport(900_000, 23, 0, 1069, 0)],
        );
        let result = evaluate(now, &old);
        assert_eq!(result.status, None);
        assert_eq!(result.reason, "no_call");
    }

    #[test]
    fn missing_logs_are_unknown_not_red() {
        let result = evaluate(1_000_000, &MediaInputs::default());
        assert_eq!(result.status, None);
        assert_eq!(result.reason, "no_logs");
    }

    #[tokio::test]
    #[ignore = "requires live Discord voice logs"]
    async fn live_voice_media_probe() {
        let result = check_voice_media().await;
        println!(
            "voice media: status={:?} reason={} audio_sent={} bytes_rx={} age={:?}",
            result.status,
            result.reason,
            result.audio_packets_sent,
            result.bytes_received,
            result.sample_age_ms
        );
        // Also evaluate the newest real stats sample at its own time, which
        // proves the parser recognizes a completed call even when it is no
        // longer active right now.
        let inputs = load_inputs();
        if let Some(latest) = inputs.transport.last() {
            let historical = evaluate(latest.ts_ms + 2_000, &inputs);
            println!(
                "last recorded call: status={:?} reason={} audio_sent={} bytes_rx={}",
                historical.status,
                historical.reason,
                historical.audio_packets_sent,
                historical.bytes_received
            );
        }
    }
}
