//! ChatGPT 사용량 조회. Codex와 함께 쓰는 5시간, 주간 한도를 Codex의 app-server에 물어본다.
//!
//! 서버에 접속하고 로그인을 갱신하는 일은 Codex가 한다. 이 앱은 토큰을 읽지 않는다.
//! 형식은 `codex app-server generate-ts`로 확인했다(Codex 0.180.0).

use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::usage::{BankedResets, FetchError, Limit, Usage, CREATE_NO_WINDOW};

/// 보통 1초면 끝난다. 로그인을 갱신하는 도중에 끊으면 풀릴 수 있어서 넉넉히 기다린다.
const TIMEOUT: Duration = Duration::from_secs(60);
/// 응답을 골라낼 요청 번호.
const READ_ID: u32 = 1;

/// Codex를 창 없이 잠깐 실행해 사용량을 한 번 조회한다. 모델을 부르지 않아 사용량을 쓰지 않는다.
pub fn fetch() -> Result<Usage, FetchError> {
    let mut codex = start().map_err(|e| match e.kind() {
        // 설치하지 않은 것도 로그인하지 않은 것과 같은 안내를 한다.
        io::ErrorKind::NotFound => FetchError::SignIn,
        _ => FetchError::Failed(e.to_string()),
    })?;
    let answer = ask(&mut codex).map_err(|e| {
        stop(&codex);
        FetchError::Failed(e.to_string())
    })?;
    read_answer(&answer)
}

/// npm으로 설치하면 codex.cmd, 설치 파일로 설치하면 codex.exe가 PATH에 있다.
fn start() -> io::Result<Child> {
    let start = |program: &str| {
        Command::new(program)
            .arg("app-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    };
    start("codex.exe").or_else(|e| match e.kind() {
        io::ErrorKind::NotFound => start("codex.cmd"),
        _ => Err(e),
    })
}

fn ask(codex: &mut Child) -> io::Result<Value> {
    let (Some(mut stdin), Some(stdout)) = (codex.stdin.take(), codex.stdout.take()) else {
        return Err(io::ErrorKind::BrokenPipe.into());
    };
    let client = json!({ "name": "llm_bar", "title": "LLM Bar", "version": env!("CARGO_PKG_VERSION") });
    for message in [
        json!({ "id": 0, "method": "initialize", "params": { "clientInfo": client } }),
        json!({ "method": "initialized" }),
        json!({ "id": READ_ID, "method": "account/rateLimits/read", "params": {} }),
    ] {
        writeln!(stdin, "{message}")?;
    }
    let (sender, answer) = mpsc::channel();
    thread::spawn(move || {
        let lines = BufReader::new(stdout).lines().map_while(Result::ok);
        let mut messages = lines.filter_map(|line| serde_json::from_str::<Value>(&line).ok());
        if let Some(message) = messages.find(|message| message["id"] == READ_ID) {
            let _ = sender.send(message);
        }
    });
    // 끝나면서 stdin이 닫히면 Codex도 스스로 끝난다. 그 전에 닫으면 답을 받지 못한다.
    answer.recv_timeout(TIMEOUT).map_err(|_| io::Error::other("Codex가 답하지 않습니다"))
}

/// codex.cmd가 띄운 프로세스까지 끝낸다. `Child::kill`은 겉의 cmd.exe만 끝낸다.
fn stop(codex: &Child) {
    let _ = Command::new("taskkill")
        .args(["/T", "/F", "/PID", &codex.id().to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
}

fn read_answer(answer: &Value) -> Result<Usage, FetchError> {
    if let Some(error) = answer["error"]["message"].as_str() {
        return Err(if error.contains("authentication required") || error.contains("failed: 401") {
            FetchError::SignIn
        } else if error.contains("failed: 429") {
            FetchError::RateLimited(None)
        } else {
            FetchError::Failed(error.to_owned())
        });
    }
    let result = &answer["result"];
    let usage = parse(&result["rateLimits"])
        .ok_or_else(|| FetchError::Failed("응답에 사용량이 없습니다".into()))?;
    Ok(Usage { resets: banked_resets(&result["rateLimitResetCredits"]), ..usage })
}

/// 개수만 오고 목록(credits)은 null일 수도 있다. 그때는 만료 시각을 모른다.
fn banked_resets(node: &Value) -> Option<BankedResets> {
    let credits = node["credits"].as_array().into_iter().flatten();
    let expires_at = credits
        .filter(|credit| credit["status"] == "available")
        .filter_map(|credit| credit["expiresAt"].as_i64())
        .min();
    Some(BankedResets {
        count: node["availableCount"].as_u64()?,
        expires_at: expires_at.map(|seconds| seconds * 1000),
    })
}

/// 5시간과 주간 한도가 둘 다 없으면 형식이 바뀐 것으로 보고 None을 돌려준다.
fn parse(limits: &Value) -> Option<Usage> {
    // 어느 자리에 어떤 한도가 오는지는 요금제마다 다를 수 있어 기간으로 찾는다.
    let window = |minutes: u32| {
        let mut windows = [&limits["primary"], &limits["secondary"]].into_iter();
        let window = windows.find(|w| w["windowDurationMins"] == minutes)?;
        Some(Limit {
            used_percent: window["usedPercent"].as_f64()?,
            resets_at: window["resetsAt"].as_i64().map(|seconds| seconds * 1000),
        })
    };
    let (five_hour, seven_day) = (window(5 * 60), window(7 * 24 * 60));
    if five_hour.is_none() && seven_day.is_none() {
        return None;
    }
    let plan = limits["planType"].as_str().map(plan_name);
    Some(Usage { plan, five_hour, seven_day, models: vec![], extra: None, resets: None })
}

/// Codex의 상태 화면과 같은 이름을 쓴다.
fn plan_name(plan: &str) -> String {
    let name = match plan {
        "free" => "Free",
        "go" => "Go",
        "plus" => "Plus",
        "prolite" => "Pro 100",
        "pro" => "Pro 200",
        "promax" => "Pro 500",
        "team" => "Business",
        "business" | "enterprise" => "Enterprise",
        "edu" => "Edu",
        other => other,
    };
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(used: f64, minutes: u32, resets_at: Option<i64>) -> Value {
        json!({ "usedPercent": used, "windowDurationMins": minutes, "resetsAt": resets_at })
    }

    #[test]
    fn reads_both_limits_and_the_plan() {
        let answer = json!({ "id": 1, "result": { "rateLimits": {
            "limitId": "codex",
            "primary": window(3.0, 300, Some(1_798_544_520)),
            "secondary": window(41.5, 10_080, None),
            "planType": "team",
        }, "rateLimitResetCredits": { "availableCount": 0, "credits": [] } } });
        let expected = Usage {
            plan: Some("Business".into()),
            five_hour: Some(Limit { used_percent: 3.0, resets_at: Some(1_798_544_520_000) }),
            seven_day: Some(Limit { used_percent: 41.5, resets_at: None }),
            models: vec![],
            extra: None,
            resets: Some(BankedResets { count: 0, expires_at: None }),
        };
        assert_eq!(read_answer(&answer), Ok(expected));
    }

    #[test]
    fn banked_resets_carry_the_earliest_expiry() {
        let credit = |status: &str, expires_at: Option<i64>| {
            json!({ "id": "fake", "status": status, "expiresAt": expires_at })
        };
        let read = |credits: Value| {
            banked_resets(&json!({ "availableCount": 2, "credits": credits })).unwrap()
        };
        let resets = |expires_at| BankedResets { count: 2, expires_at };
        let mixed = json!([
            credit("available", None),
            credit("available", Some(1_799_200_000)),
            credit("available", Some(1_799_100_000)),
            credit("redeemed", Some(1_799_000_000)),
        ]);
        assert_eq!(read(mixed), resets(Some(1_799_100_000_000)));
        assert_eq!(read(json!([credit("available", None)])), resets(None));
        assert_eq!(read(json!(null)), resets(None));
        // 개수를 모르면 "없음"으로 보이지 않게 비워 둔다.
        for unknown in [json!(null), json!({}), json!({ "availableCount": null, "credits": [] })] {
            assert_eq!(banked_resets(&unknown), None);
        }
    }

    #[test]
    fn limits_are_told_apart_by_their_length() {
        let weekly = json!({ "primary": window(7.0, 10_080, None), "secondary": null });
        let usage = parse(&weekly).unwrap();
        assert_eq!(usage.five_hour, None);
        assert_eq!(usage.seven_day, Some(Limit { used_percent: 7.0, resets_at: None }));
        assert_eq!(usage.plan, None);
    }

    #[test]
    fn an_answer_without_known_limits_is_not_usage() {
        for limits in [
            json!(null),
            json!({ "primary": null, "secondary": null, "planType": "free" }),
            json!({ "primary": window(7.0, 43_200, None) }),
            json!({ "primary": { "usedPercent": "7%", "windowDurationMins": 300 } }),
        ] {
            let answer = json!({ "id": 1, "result": { "rateLimits": limits } });
            assert!(matches!(read_answer(&answer), Err(FetchError::Failed(_))), "{answer}");
        }
    }

    #[test]
    fn errors_are_told_apart() {
        let read = |message: &str| {
            read_answer(&json!({ "id": 1, "error": { "code": -32600, "message": message } }))
        };
        let failed = |status: &str| {
            read(&format!("failed to fetch codex rate limits: GET https://example.test failed: {status}; body="))
        };
        for message in [
            "codex account authentication required to read rate limits",
            "chatgpt authentication required to read rate limits",
        ] {
            assert_eq!(read(message), Err(FetchError::SignIn));
        }
        assert_eq!(failed("401 Unauthorized"), Err(FetchError::SignIn));
        assert_eq!(failed("429 Too Many Requests"), Err(FetchError::RateLimited(None)));
        assert!(matches!(failed("500 Internal Server Error"), Err(FetchError::Failed(_))));
    }

    /// 이 PC에 로그인된 Codex로 실제로 조회한다: cargo test -- --ignored
    #[test]
    #[ignore = "Codex 로그인과 인터넷이 필요하다"]
    fn asks_the_installed_codex() {
        let usage = fetch().unwrap();
        assert!(usage.five_hour.is_some() || usage.seven_day.is_some());
        assert!(usage.resets.is_some());
    }
}
