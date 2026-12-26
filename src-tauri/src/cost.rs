//! 이 PC에 남은 Claude Code 기록으로 사용한 금액을 어림한다.
//!
//! 구독 요금제는 쓴 만큼 돈을 내지 않으므로, 같은 양을 API로 썼을 때의 요금을 구한다.
//! 기록 파일만 읽고 서버에는 묻지 않는다. 대화 내용은 읽어도 보관하지 않는다.
//! 기록을 세는 방법은 Pane(MIT)의 spend.rs를 참고했다.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use memchr::memmem;
use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::poller::Poller;
use crate::usage::{self, Limit};

/// 2026년 12월 24일 서울 외환시장 종가(1,335.4원). 환율을 받아 오려면
/// api.anthropic.com이 아닌 곳에 접속해야 해서 값을 고정해 둔다.
const WON_PER_DOLLAR: f64 = 1335.0;
const HOUR_MS: i64 = 60 * 60 * 1000;
const WEEK_MS: i64 = 7 * 24 * HOUR_MS;

/// 한도별로 이번 구간에 쓴 금액(원).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cost {
    five_hour: Option<f64>,
    seven_day: Option<f64>,
    /// 요금을 모르는 모델이 있어 실제보다 적게 나온다.
    incomplete: bool,
    won_per_dollar: f64,
}

/// 처음에는 일주일 치 기록을 모두 읽어 몇 초 걸릴 수 있으므로 화면 스레드 밖에서 돈다.
#[tauri::command(async)]
pub fn cost(app: AppHandle) -> Cost {
    let state = app.state::<Mutex<CostLog>>();
    let mut log = state.lock().unwrap();
    if let Some(dir) = usage::config_dir() {
        log.update(&dir.join("projects"), usage::now_ms() - WEEK_MS);
    }
    let latest = app.state::<Poller>().latest().usage;
    let spent = |limit: Option<&Limit>, period: i64| {
        Some(log.dollars_since(limit?.resets_at? - period) * WON_PER_DOLLAR)
    };
    Cost {
        five_hour: spent(latest.as_ref().and_then(|u| u.five_hour.as_ref()), 5 * HOUR_MS),
        seven_day: spent(latest.as_ref().and_then(|u| u.seven_day.as_ref()), WEEK_MS),
        incomplete: log.messages.values().any(|m| m.dollars.is_none()),
        won_per_dollar: WON_PER_DOLLAR,
    }
}

struct Message {
    /// 응답을 받은 시각(epoch ms).
    at: i64,
    /// 요금을 모르는 모델이면 None.
    dollars: Option<f64>,
}

#[derive(Default)]
pub struct CostLog {
    /// 파일마다 어디까지 읽었는지. 기록은 뒤에 덧붙기만 하므로 다음에는 그 뒤만 읽는다.
    offsets: HashMap<PathBuf, u64>,
    /// 메시지 ID별 금액. 한 메시지가 여러 줄이나 여러 파일에 나와도 한 번만 센다.
    messages: HashMap<String, Message>,
}

impl CostLog {
    /// `dir` 아래의 기록에서 새로 늘어난 부분을 읽고, `since`보다 오래된 것은 버린다.
    fn update(&mut self, dir: &Path, since: i64) {
        self.messages.retain(|_, message| message.at >= since);
        let mut files = Vec::new();
        let oldest = SystemTime::UNIX_EPOCH + Duration::from_millis(since.max(0) as u64);
        find_logs(dir, oldest, &mut files);
        for path in files {
            if let Err(e) = self.read(&path, since) {
                eprintln!("사용 기록을 읽지 못했습니다: {e}");
            }
        }
    }

    fn read(&mut self, path: &Path, since: i64) -> io::Result<()> {
        let mut file = File::open(path)?;
        let mut offset = self.offsets.get(path).copied().unwrap_or(0);
        // 읽은 곳보다 짧아졌으면 새로 쓴 파일이다.
        if file.metadata()?.len() < offset {
            offset = 0;
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut reader = BufReader::with_capacity(1 << 20, file);
        let usage = memmem::Finder::new(b"\"usage\"");
        let mut line = Vec::new();
        // 줄바꿈이 없는 마지막 줄은 쓰는 중이므로 다음에 읽는다.
        while reader.read_until(b'\n', &mut line)? > 0 && line.ends_with(b"\n") {
            offset += line.len() as u64;
            // 기록 대부분은 대화 내용이다. 사용량이 있는 줄만 해석한다.
            if usage.find(&line).is_some() {
                self.add(&line, since);
            }
            line.clear();
        }
        self.offsets.insert(path.to_owned(), offset);
        Ok(())
    }

    fn add(&mut self, line: &[u8], since: i64) {
        let Ok(entry) = serde_json::from_slice::<Value>(line) else { return };
        let message = &entry["message"];
        let (Some(id), Some(at)) =
            (message["id"].as_str(), entry["timestamp"].as_str().and_then(usage::parse_time))
        else {
            return;
        };
        if entry["type"] != "assistant" || at < since || self.messages.contains_key(id) {
            return;
        }
        let tokens = Tokens::read(&message["usage"]);
        // Claude Code가 스스로 만든 안내문은 모델을 부르지 않아 토큰이 없다.
        if tokens.prompt() + tokens.output > 0.0 {
            let dollars = message["model"].as_str().and_then(|model| tokens.dollars(model));
            self.messages.insert(id.to_owned(), Message { at, dollars });
        }
    }

    fn dollars_since(&self, since: i64) -> f64 {
        let recent = self.messages.values().filter(|message| message.at >= since);
        recent.filter_map(|message| message.dollars).sum()
    }
}

/// `oldest` 뒤에 바뀐 기록 파일을 하위 폴더까지 찾는다.
fn find_logs(dir: &Path, oldest: SystemTime, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            find_logs(&path, oldest, found);
        } else if path.extension().is_some_and(|extension| extension == "jsonl")
            && fs::metadata(&path).and_then(|m| m.modified()).is_ok_and(|at| at >= oldest)
        {
            found.push(path);
        }
    }
}

struct Tokens {
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write_5m: f64,
    cache_write_1h: f64,
    fast: bool,
}

impl Tokens {
    fn read(usage: &Value) -> Self {
        let count = |value: &Value| value.as_f64().unwrap_or(0.0);
        let cache_write_1h = count(&usage["cache_creation"]["ephemeral_1h_input_tokens"]);
        Self {
            input: count(&usage["input_tokens"]),
            output: count(&usage["output_tokens"]),
            cache_read: count(&usage["cache_read_input_tokens"]),
            cache_write_5m: count(&usage["cache_creation_input_tokens"]) - cache_write_1h,
            cache_write_1h,
            fast: usage["speed"] == "fast",
        }
    }

    fn prompt(&self) -> f64 {
        self.input + self.cache_read + self.cache_write_5m + self.cache_write_1h
    }

    fn dollars(&self, model: &str) -> Option<f64> {
        let (input, output, cache_read) = price(model, self.prompt())?;
        // 캐시에 쓰는 값은 입력 요금의 1.25배(5분)와 2배(1시간)다.
        let written = 1.25 * self.cache_write_5m + 2.0 * self.cache_write_1h;
        let sum = (self.input + written) * input + self.output * output + self.cache_read * cache_read;
        let speed = if self.fast { 2.0 } else { 1.0 };
        Some(sum * speed / 1_000_000.0)
    }
}

/// 100만 토큰당 달러: (입력, 출력, 캐시 읽기).
/// https://platform.claude.com/docs/en/about-claude/pricing 에서 2026-12-26에 확인했다.
fn price(model: &str, prompt_tokens: f64) -> Option<(f64, f64, f64)> {
    // 오래된 모델은 ID 끝에 날짜가 붙는다(claude-haiku-4-5-20251001).
    let name = match model.rsplit_once('-') {
        Some((name, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => model,
    };
    Some(match name {
        "claude-fable-5-2" | "claude-mythos-5-2" => (8.0, 40.0, 0.2),
        "claude-fable-5-1" | "claude-mythos-5-1" => (10.0, 50.0, 0.25),
        "claude-fable-5" | "claude-mythos-5" => (10.0, 50.0, 1.0),
        "claude-opus-5-6" | "claude-opus-5-5" => (4.0, 20.0, 0.2),
        "claude-opus-5" | "claude-opus-4-8" | "claude-opus-4-7" | "claude-opus-4-6"
        | "claude-opus-4-5" => (5.0, 25.0, 0.5),
        "claude-sonnet-5-6" | "claude-sonnet-5-5" => (2.0, 10.0, 0.1),
        "claude-sonnet-5" => (2.0, 10.0, 0.2),
        "claude-sonnet-4-6" => (3.0, 15.0, 0.3),
        "claude-haiku-5-5" if prompt_tokens > 100_000.0 => (0.5, 2.5, 0.05),
        "claude-haiku-5-5" => (0.1, 0.5, 0.01),
        "claude-haiku-4-5" => (1.0, 5.0, 0.1),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    /// 2026-12-26T00:00:00Z
    const NOW_MS: i64 = 1_798_243_200_000;

    fn dollars(model: &str, usage: Value) -> Option<f64> {
        // 소수 오차를 없앤다.
        Tokens::read(&usage).dollars(model).map(|d| (d * 1e6).round() / 1e6)
    }

    #[test]
    fn each_kind_of_token_has_its_own_price() {
        let usage = json!({
            "input_tokens": 1_000_000, "output_tokens": 100_000,
            "cache_read_input_tokens": 10_000_000, "cache_creation_input_tokens": 3_000_000,
            "cache_creation": { "ephemeral_5m_input_tokens": 1_000_000, "ephemeral_1h_input_tokens": 2_000_000 },
        });
        // 입력 4 + 출력 2 + 캐시 읽기 2 + 5분 쓰기 5 + 1시간 쓰기 16
        assert_eq!(dollars("claude-opus-5-6", usage), Some(29.0));
        // 나눠 적지 않은 캐시 쓰기는 5분으로 본다.
        let write = json!({ "cache_creation_input_tokens": 1_000_000 });
        assert_eq!(dollars("claude-sonnet-5-6", write), Some(2.5));
    }

    #[test]
    fn fast_mode_costs_twice_as_much() {
        let usage = |speed: &str| json!({ "input_tokens": 1_000_000, "speed": speed });
        assert_eq!(dollars("claude-opus-5-5", usage("standard")), Some(4.0));
        assert_eq!(dollars("claude-opus-5-5", usage("fast")), Some(8.0));
    }

    #[test]
    fn haiku_5_5_costs_more_for_long_prompts() {
        let usage = |read: u32| json!({ "cache_read_input_tokens": read, "output_tokens": 100_000 });
        assert_eq!(dollars("claude-haiku-5-5", usage(100_000)), Some(0.051));
        assert_eq!(dollars("claude-haiku-5-5", usage(200_000)), Some(0.26));
    }

    #[test]
    fn dated_ids_share_a_price_and_new_models_have_none() {
        assert_eq!(price("claude-haiku-4-5-20251001", 0.0), price("claude-haiku-4-5", 0.0));
        assert!(price("claude-haiku-4-5", 0.0).is_some());
        // 요금표에 없는 새 모델을 이름이 비슷한 모델로 넘겨짚지 않는다.
        for model in ["claude-opus-5-7", "claude-opus-6", "claude-opus-5-6-fast", ""] {
            assert_eq!(price(model, 0.0), None, "{model}");
        }
    }

    /// 입력 100만 토큰을 쓴 기록 한 줄. Opus 5.6이면 4달러다.
    fn line(id: &str, model: &str, timestamp: &str) -> String {
        let usage = json!({ "input_tokens": 1_000_000 });
        let message = json!({ "id": id, "model": model, "usage": usage });
        json!({ "type": "assistant", "timestamp": timestamp, "message": message }).to_string() + "\n"
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("claude-bar-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("project/session/subagents")).unwrap();
        dir
    }

    #[test]
    fn messages_are_counted_once_and_by_time() {
        let dir = temp_dir("cost");
        let opus = |id, time| line(id, "claude-opus-5-6", time);
        let main = [
            opus("old", "2026-12-18T23:59:59Z"),
            opus("monday", "2026-12-21T00:00:00.123Z"),
            opus("today", "2026-12-25T23:00:00Z"),
            opus("today", "2026-12-25T23:00:01Z"),
            "{ broken \"usage\"\n".into(),
            json!({ "type": "user", "message": { "usage": 1 } }).to_string() + "\n",
        ];
        fs::write(dir.join("project/main.jsonl"), main.concat()).unwrap();
        // 이어 쓴 세션은 앞의 메시지를 그대로 베낀다.
        let copy = opus("today", "2026-12-25T23:00:00Z") + &opus("agent", "2026-12-25T23:30:00Z");
        fs::write(dir.join("project/session/subagents/agent.jsonl"), copy).unwrap();
        fs::write(dir.join("project/notes.txt"), opus("text", "2026-12-25T23:00:00Z")).unwrap();

        let mut log = CostLog::default();
        log.update(&dir, NOW_MS - WEEK_MS);
        assert_eq!(log.dollars_since(NOW_MS - WEEK_MS), 12.0);
        assert_eq!(log.dollars_since(NOW_MS - 5 * HOUR_MS), 8.0);
        assert_eq!(log.dollars_since(NOW_MS), 0.0);

        // 시간이 지나면 오래된 메시지는 빠진다.
        log.update(&dir, NOW_MS - 5 * HOUR_MS);
        assert_eq!(log.messages.len(), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn only_what_was_added_is_read_next_time() {
        let dir = temp_dir("cost-tail");
        let path = dir.join("project/main.jsonl");
        let opus = |id| line(id, "claude-opus-5-6", "2026-12-25T23:00:00Z");
        let half = opus("b");
        fs::write(&path, opus("a") + &half[..40]).unwrap();

        let mut log = CostLog::default();
        let since = NOW_MS - WEEK_MS;
        log.update(&dir, since);
        assert_eq!(log.dollars_since(since), 4.0);

        // 쓰다 만 줄은 끝까지 쓴 다음에 센다.
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all((half[40..].to_owned() + &opus("c")).as_bytes()).unwrap();
        log.update(&dir, since);
        assert_eq!(log.dollars_since(since), 12.0);
        assert_eq!(log.offsets[&path], fs::metadata(&path).unwrap().len());

        // 더 짧은 파일로 바뀌면 처음부터 읽는다.
        fs::write(&path, opus("d")).unwrap();
        log.update(&dir, since);
        assert_eq!(log.dollars_since(since), 16.0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn unknown_models_are_noticed_but_placeholders_are_not() {
        let mut log = CostLog::default();
        let time = "2026-12-25T23:00:00Z";
        let empty = json!({ "id": "x", "model": "<synthetic>", "usage": { "input_tokens": 0 } });
        let entry = json!({ "type": "assistant", "timestamp": time, "message": empty });
        log.add(entry.to_string().as_bytes(), 0);
        assert!(log.messages.is_empty());

        log.add(line("y", "claude-opus-9", time).as_bytes(), 0);
        assert!(log.messages["y"].dollars.is_none());
        assert_eq!(log.dollars_since(0), 0.0);
    }
}
