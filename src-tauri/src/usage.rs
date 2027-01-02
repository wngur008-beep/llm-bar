//! Claude 사용량 조회. 공개 문서로 보장된 API가 아니라서 인증 파일, 요청, 응답 형식에
//! 기대는 코드를 모두 이 파일에 모았다. Pane(MIT)의 providers/claude.rs에서 옮겼다.
//! 결과를 담는 형식은 ChatGPT(chatgpt.rs)도 함께 쓴다.
//!
//! 인증 파일은 읽기만 한다. 토큰은 요청 헤더에만 쓰고 이 파일 밖으로 내보내지 않는다.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use time::format_description::well_known::{Rfc2822, Rfc3339};
use time::OffsetDateTime;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::Agent;

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const USER_AGENT: &str = concat!("llm-bar/", env!("CARGO_PKG_VERSION"));
const DAY_SECS: u64 = 24 * 60 * 60;
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// 갱신 도중에 끊으면 로그인이 풀릴 수 있어서, 보통 몇 초면 끝나지만 넉넉히 기다린다.
const RENEW_TIMEOUT: Duration = Duration::from_secs(60);
/// 브라우저에서 로그인하지 않고 닫으면 Claude Code는 계속 기다린다. 그때 끊을 시간이다.
pub const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// 응답에 없는 항목은 비워 두고 화면에서 숨긴다.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    /// 요금제 이름. 응답에는 없어서 인증 파일에서 읽는다.
    pub plan: Option<String>,
    pub five_hour: Option<Limit>,
    pub seven_day: Option<Limit>,
    /// 모델별 주간 한도.
    pub models: Vec<ModelLimit>,
    pub extra: Option<ExtraUsage>,
    /// ChatGPT만 알 수 있다. Claude 서버는 이 앱에 알려 주지 않는다.
    pub resets: Option<BankedResets>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    pub used_percent: f64,
    /// 초기화 시각(epoch ms).
    pub resets_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ModelLimit {
    pub model: String,
    pub limit: Limit,
}

/// 한도를 넘겨 쓰고 따로 내는 추가 사용량.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtraUsage {
    pub used: f64,
    pub monthly_limit: Option<f64>,
    pub currency: String,
}

/// 받아 두고 아직 쓰지 않은 한도 초기화.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BankedResets {
    pub count: u64,
    /// 가장 먼저 만료되는 것의 만료 시각(epoch ms).
    pub expires_at: Option<i64>,
}

#[derive(Debug, PartialEq)]
pub enum FetchError {
    /// 로그인하지 않았거나 로그인 기한이 끝났다. 사용자가 다시 로그인해야 한다.
    SignIn,
    /// 로그인은 남아 있고 토큰만 만료됐다. Claude Code가 갱신할 수 있다.
    Expired,
    /// 서버가 요청을 제한했다. 얼마나 기다리라고 했는지도 담는다.
    RateLimited(Option<Duration>),
    Failed(String),
}

pub fn client() -> Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .user_agent(USER_AGENT)
        // 토큰이 다른 주소로 가지 않게 한다.
        .https_only(true)
        .max_redirects(0)
        // 요청 제한은 헤더와 본문까지 봐야 알 수 있어서 응답을 그대로 받는다.
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .new_agent()
}

/// 인증 파일을 새로 읽어 사용량을 한 번 조회한다. 토큰이 만료됐으면 서버를 부르지 않는다.
pub fn fetch(client: &Agent) -> Result<Usage, FetchError> {
    let now = OffsetDateTime::now_utc();
    let credentials = read_credentials().ok_or(FetchError::SignIn)?;
    let token = access_token(&credentials, now)?;
    let mut response = client
        .get(USAGE_URL)
        .header("authorization", format!("Bearer {token}"))
        .header("anthropic-beta", "oauth-2025-04-20")
        .call()
        .map_err(|e| FetchError::Failed(e.to_string()))?;
    let body = response.body_mut().read_to_string().unwrap_or_default();
    let retry_after = response.headers().get("retry-after").and_then(|v| v.to_str().ok());
    let usage = read_response(response.status().as_u16(), retry_after, &body, now)?;
    Ok(Usage { plan: plan(&credentials), ..usage })
}

/// Claude Code를 창 없이 잠깐 실행해서 만료된 토큰을 스스로 갱신하게 한다.
/// `/usage`는 모델을 부르지 않는 내장 명령이라 사용량을 쓰지 않는다.
pub fn renew_sign_in() -> Result<(), FetchError> {
    let dir = config_dir().ok_or(FetchError::SignIn)?;
    let claude = claude(&["-p", "/usage", "--safe-mode", "--no-session-persistence"])
        .current_dir(dir)
        .spawn()
        // 설치하지 않은 것도 로그인하지 않은 것과 같은 안내를 한다.
        .map_err(|_| FetchError::SignIn)?;
    wait(claude, RENEW_TIMEOUT).map_err(FetchError::Failed)
}

/// Claude Code의 로그인 화면을 기본 브라우저로 연다. 로그인을 마치면 Claude Code가
/// 인증 파일을 새로 쓰고 끝난다.
pub fn start_sign_in() -> io::Result<Child> {
    claude(&["auth", "login"]).spawn()
}

/// Claude Code를 창 없이 실행하는 명령.
fn claude(args: &[&str]) -> Command {
    let mut command = Command::new("claude");
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    command
}

/// Claude Code가 끝날 때까지 기다리고, `timeout`이 지나면 끊는다.
pub fn wait(mut claude: Child, timeout: Duration) -> Result<(), String> {
    let started = Instant::now();
    while claude.try_wait().map_err(|e| e.to_string())?.is_none() {
        if started.elapsed() > timeout {
            let _ = claude.kill();
            return Err("Claude Code가 끝나지 않습니다".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Claude Code가 인증 파일과 대화 기록을 두는 폴더.
pub fn config_dir() -> Option<PathBuf> {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) => Some(PathBuf::from(dir)),
        None => Some(std::env::home_dir()?.join(".claude")),
    }
}

fn read_credentials() -> Option<String> {
    std::fs::read_to_string(config_dir()?.join(".credentials.json")).ok()
}

/// 만료되지 않은 토큰만 돌려준다. 로그인 기한이 끝나거나 로그인이 거부되면 Claude Code가
/// 갱신 토큰을 비운다. 그래서 갱신 토큰이 남아 있으면 아직 갱신할 수 있는 것으로 본다.
fn access_token(credentials: &str, now: OffsetDateTime) -> Result<String, FetchError> {
    // 파일 내용을 흘리지 않도록 읽지 못한 이유는 버린다.
    let doc: Value = serde_json::from_str(credentials).map_err(|_| FetchError::SignIn)?;
    let oauth = &doc["claudeAiOauth"];
    let token = |key: &str| oauth[key].as_str().filter(|token| !token.is_empty());
    let expired = oauth["expiresAt"].as_f64().is_some_and(|at| at <= epoch_ms(now) as f64);
    match token("accessToken") {
        Some(access) if !expired => Ok(access.to_owned()),
        _ if token("refreshToken").is_some() => Err(FetchError::Expired),
        _ => Err(FetchError::SignIn),
    }
}

fn plan(credentials: &str) -> Option<String> {
    let doc: Value = serde_json::from_str(credentials).ok()?;
    let oauth = &doc["claudeAiOauth"];
    let tier = oauth["rateLimitTier"].as_str().unwrap_or_default();
    let name = match oauth["subscriptionType"].as_str()? {
        "pro" => "Pro",
        // Max 20x는 Ultra로 이름이 바뀌었지만 파일에는 그대로 max로 남는다.
        "max" if tier.ends_with("_max_20x") => "Ultra",
        "max" => "Max",
        "team" => "Team",
        "enterprise" => "Enterprise",
        other => other,
    };
    Some(name.to_owned())
}

fn read_response(
    status: u16,
    retry_after: Option<&str>,
    body: &str,
    now: OffsetDateTime,
) -> Result<Usage, FetchError> {
    let body: Value = serde_json::from_str(body).unwrap_or_default();
    let error = body["error"]["type"].as_str().unwrap_or_default();
    match status {
        200 => parse(&body).ok_or_else(|| FetchError::Failed("응답에 사용량이 없습니다".into())),
        401 => Err(FetchError::Expired),
        // 요청 제한을 403과 rate_limit_error로 알리기도 한다.
        _ if status == 429 || error == "rate_limit_error" => {
            Err(FetchError::RateLimited(retry_after.and_then(|v| wait_time(v, now))))
        }
        _ => Err(FetchError::Failed(format!("HTTP {status} {error}"))),
    }
}

/// Retry-After는 초나 날짜로 온다. 0은 얼마나 기다릴지 모른다는 뜻으로 보고 버린다.
fn wait_time(retry_after: &str, now: OffsetDateTime) -> Option<Duration> {
    let seconds = match retry_after.parse::<u64>() {
        Ok(seconds) => seconds,
        Err(_) => {
            let until = OffsetDateTime::parse(retry_after, &Rfc2822).ok()?;
            u64::try_from((until - now).whole_seconds()).ok()?
        }
    };
    // 터무니없이 큰 값을 받아도 시각 계산이 넘치지 않게 한다.
    (seconds > 0).then(|| Duration::from_secs(seconds.min(DAY_SECS)))
}

/// 5시간과 주간 한도가 둘 다 없으면 형식이 바뀐 것으로 보고 None을 돌려준다.
fn parse(body: &Value) -> Option<Usage> {
    let window = |key: &str| limit(&body[key]["utilization"], &body[key]["resets_at"]);
    let (five_hour, seven_day) = (window("five_hour"), window("seven_day"));
    if five_hour.is_none() && seven_day.is_none() {
        return None;
    }

    let mut models: Vec<ModelLimit> = body["limits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["kind"] == "weekly_scoped")
        .filter_map(|entry| {
            let model = entry["scope"]["model"]["display_name"].as_str()?.to_owned();
            Some(ModelLimit { model, limit: limit(&entry["percent"], &entry["resets_at"])? })
        })
        .collect();
    // 예전 형식의 필드. 같은 모델이 limits에도 있으면 한 번만 넣는다.
    for (model, key) in [("Sonnet", "seven_day_sonnet"), ("Opus", "seven_day_opus")] {
        if models.iter().any(|m| m.model.contains(model)) {
            continue;
        }
        models.extend(window(key).map(|limit| ModelLimit { model: model.into(), limit }));
    }

    let extra = extra_usage(&body["extra_usage"]);
    Some(Usage { plan: None, five_hour, seven_day, models, extra, resets: None })
}

fn limit(percent: &Value, resets_at: &Value) -> Option<Limit> {
    Some(Limit { used_percent: percent.as_f64()?, resets_at: reset_time(resets_at) })
}

/// 금액은 통화의 가장 작은 단위(달러면 센트)로 온다.
fn extra_usage(node: &Value) -> Option<ExtraUsage> {
    if node["is_enabled"] != true {
        return None;
    }
    let decimals = node["decimal_places"].as_i64().unwrap_or(2) as i32;
    let amount = |key: &str| node[key].as_f64().map(|minor| minor / 10f64.powi(decimals));
    Some(ExtraUsage {
        used: amount("used_credits")?,
        monthly_limit: amount("monthly_limit"),
        currency: node["currency"].as_str().unwrap_or("USD").to_owned(),
    })
}

/// 초기화 시각은 RFC 3339 문자열이나 epoch 숫자(1e10보다 작으면 초, 아니면 ms)로 온다.
fn reset_time(value: &Value) -> Option<i64> {
    if let Some(text) = value.as_str() {
        return parse_time(text);
    }
    let number = value.as_f64()?;
    let ms = if number < 1e10 { number * 1000.0 } else { number };
    Some(ms as i64)
}

/// RFC 3339 시각을 epoch ms로 바꾼다.
pub fn parse_time(text: &str) -> Option<i64> {
    OffsetDateTime::parse(text, &Rfc3339).ok().map(epoch_ms)
}

pub fn now_ms() -> i64 {
    epoch_ms(OffsetDateTime::now_utc())
}

fn epoch_ms(time: OffsetDateTime) -> i64 {
    (time.unix_timestamp_nanos() / 1_000_000) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 2026-12-26T00:00:00Z
    const NOW_MS: i64 = 1_798_243_200_000;
    const MINUTE: i64 = 60_000;

    fn now() -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(NOW_MS / 1000).unwrap()
    }

    fn limit_of(used_percent: f64, resets_at: Option<i64>) -> Limit {
        Limit { used_percent, resets_at }
    }

    #[test]
    fn reads_every_known_field() {
        let usage = parse(&json!({
            "five_hour": { "utilization": 42.0, "resets_at": "2026-12-26T02:14:00+00:00" },
            "seven_day": { "utilization": 38, "resets_at": "2026-12-26T09:30:00+09:00" },
            "seven_day_sonnet": { "utilization": 5.5, "resets_at": null },
            "seven_day_opus": { "utilization": 0.0, "resets_at": "2026-12-26T00:01:00Z" },
            "limits": [
                { "kind": "session", "percent": 42 },
                { "kind": "weekly_scoped", "percent": 12.5, "resets_at": "2026-12-26T00:02:00Z",
                  "scope": { "model": { "display_name": "Fable 5.1" } } },
            ],
            "extra_usage": { "is_enabled": true, "used_credits": 1234, "monthly_limit": 5000 },
            "added_later": { "utilization": 1 },
        }))
        .unwrap();
        let model = |model: &str, limit| ModelLimit { model: model.into(), limit };
        assert_eq!(
            usage,
            Usage {
                plan: None,
                five_hour: Some(limit_of(42.0, Some(NOW_MS + 134 * MINUTE))),
                seven_day: Some(limit_of(38.0, Some(NOW_MS + 30 * MINUTE))),
                models: vec![
                    model("Fable 5.1", limit_of(12.5, Some(NOW_MS + 2 * MINUTE))),
                    model("Sonnet", limit_of(5.5, None)),
                    model("Opus", limit_of(0.0, Some(NOW_MS + MINUTE))),
                ],
                extra: Some(ExtraUsage {
                    used: 12.34,
                    monthly_limit: Some(50.0),
                    currency: "USD".into(),
                }),
                resets: None,
            }
        );
    }

    #[test]
    fn missing_null_and_malformed_fields_are_left_out() {
        let only_week = Usage {
            plan: None,
            five_hour: None,
            seven_day: Some(limit_of(7.0, None)),
            models: vec![],
            extra: None,
            resets: None,
        };
        let sparse = json!({ "seven_day": { "utilization": 7 } });
        assert_eq!(parse(&sparse).unwrap(), only_week);

        let malformed = json!({
            "five_hour": { "utilization": "42%", "resets_at": 5 },
            "seven_day": { "utilization": 7, "resets_at": "soon" },
            "seven_day_sonnet": null,
            "seven_day_opus": [],
            "limits": [
                null,
                { "kind": "weekly_scoped", "percent": 3 },
                { "kind": "weekly_scoped", "scope": { "model": { "display_name": "Fable 5.1" } } },
            ],
            "extra_usage": null,
        });
        assert_eq!(parse(&malformed).unwrap(), only_week);
    }

    #[test]
    fn a_response_without_the_main_limits_is_not_usage() {
        for body in [json!({}), json!(null), json!({ "five_hour": null, "limits": [] })] {
            assert_eq!(parse(&body), None);
        }
    }

    #[test]
    fn a_model_listed_twice_is_kept_once() {
        let usage = parse(&json!({
            "five_hour": { "utilization": 1 },
            "seven_day_sonnet": { "utilization": 20 },
            "seven_day_opus": { "utilization": 30 },
            "limits": [{ "kind": "weekly_scoped", "percent": 21,
                         "scope": { "model": { "display_name": "Sonnet 5.6" } } }],
        }))
        .unwrap();
        let names: Vec<_> = usage.models.iter().map(|m| m.model.as_str()).collect();
        assert_eq!(names, ["Sonnet 5.6", "Opus"]);
    }

    #[test]
    fn reset_time_accepts_text_seconds_and_milliseconds() {
        let ms = Some(NOW_MS);
        assert_eq!(reset_time(&json!("2026-12-26T00:00:00Z")), ms);
        assert_eq!(reset_time(&json!("2026-12-26T09:00:00+09:00")), ms);
        assert_eq!(reset_time(&json!("2026-12-26T00:00:00.123456+00:00")), Some(NOW_MS + 123));
        assert_eq!(reset_time(&json!(NOW_MS / 1000)), ms);
        assert_eq!(reset_time(&json!(NOW_MS)), ms);
        for value in [json!(null), json!(""), json!("2026-12-26"), json!(true), json!({})] {
            assert_eq!(reset_time(&value), None);
        }
    }

    #[test]
    fn extra_usage_is_hidden_unless_enabled() {
        let extra = extra_usage(&json!({
            "is_enabled": true, "used_credits": 5000, "monthly_limit": null,
            "currency": "KRW", "decimal_places": 0,
        }));
        let expected = ExtraUsage { used: 5000.0, monthly_limit: None, currency: "KRW".into() };
        assert_eq!(extra, Some(expected));
        for node in [
            json!({ "is_enabled": false, "used_credits": 50, "monthly_limit": 100 }),
            json!({ "is_enabled": true, "used_credits": null }),
            json!({}),
        ] {
            assert_eq!(extra_usage(&node), None);
        }
    }

    #[test]
    fn only_an_unexpired_token_is_used() {
        let file = |oauth: Value| json!({ "claudeAiOauth": oauth, "mcpOAuth": {} }).to_string();
        let token = |oauth: Value| access_token(&file(oauth), now());
        let valid = Ok("fake-token".to_owned());
        assert_eq!(token(json!({ "accessToken": "fake-token", "expiresAt": NOW_MS + 1 })), valid);
        // 만료 시각을 모르면 서버가 판단하게 둔다.
        assert_eq!(token(json!({ "accessToken": "fake-token" })), valid);

        let sign_in = Err(FetchError::SignIn);
        assert_eq!(token(json!({ "accessToken": "fake-token", "expiresAt": NOW_MS })), sign_in);
        assert_eq!(token(json!({ "accessToken": "", "expiresAt": NOW_MS + 1 })), sign_in);
        assert_eq!(token(json!({ "expiresAt": NOW_MS + 1 })), sign_in);
        for text in ["", "{ broken", "{}", "[]"] {
            assert_eq!(access_token(text, now()), sign_in);
        }
    }

    /// 갱신 토큰이 남아 있는데 로그인하라고 하면 안 된다. 인터넷이 잠깐 끊겨도 이 상태가 된다.
    #[test]
    fn an_expired_token_is_told_apart_from_an_ended_sign_in() {
        let state = |access: &str, refresh: &str, expires_at: i64| {
            let oauth = json!({ "accessToken": access, "refreshToken": refresh, "expiresAt": expires_at });
            access_token(&json!({ "claudeAiOauth": oauth }).to_string(), now())
        };
        assert_eq!(state("fake-token", "fake-refresh", NOW_MS), Err(FetchError::Expired));
        assert_eq!(state("", "fake-refresh", NOW_MS + 1), Err(FetchError::Expired));
        // 로그인 기한이 끝나면 Claude Code가 파일을 이렇게 바꾼다.
        assert_eq!(state("", "", 0), Err(FetchError::SignIn));
    }

    #[test]
    fn plan_names_come_from_the_credentials() {
        let name = |oauth: Value| plan(&json!({ "claudeAiOauth": oauth }).to_string());
        let max = |tier: &str| name(json!({ "subscriptionType": "max", "rateLimitTier": tier }));
        assert_eq!(name(json!({ "subscriptionType": "pro" })).as_deref(), Some("Pro"));
        assert_eq!(max("default_claude_max_5x").as_deref(), Some("Max"));
        assert_eq!(max("default_claude_max_20x").as_deref(), Some("Ultra"));
        assert_eq!(name(json!({ "subscriptionType": "new" })).as_deref(), Some("new"));
        assert_eq!(name(json!({})), None);
        assert_eq!(plan("{ broken"), None);
    }

    #[test]
    fn rate_limits_carry_the_time_to_wait() {
        let limited = |status, header, body| match read_response(status, header, body, now()) {
            Err(FetchError::RateLimited(wait)) => wait.map(|w| w.as_secs()),
            other => panic!("요청 제한이 아님: {other:?}"),
        };
        assert_eq!(limited(429, Some("120"), ""), Some(120));
        assert_eq!(limited(429, Some("Sat, 26 Dec 2026 00:10:00 GMT"), ""), Some(600));
        assert_eq!(limited(429, Some("99999999999999999"), ""), Some(DAY_SECS));
        for useless in [None, Some("0"), Some("soon"), Some("Fri, 25 Dec 2026 00:00:00 GMT")] {
            assert_eq!(limited(429, useless, ""), None);
        }
        let body = r#"{ "error": { "type": "rate_limit_error", "message": "..." } }"#;
        assert_eq!(limited(403, Some("3600"), body), Some(3600));
        assert_eq!(limited(403, None, body), None);
    }

    #[test]
    fn other_responses_are_told_apart() {
        let read = |status, body| read_response(status, None, body, now());
        assert!(read(200, r#"{ "five_hour": { "utilization": 1 } }"#).is_ok());
        assert_eq!(read(401, ""), Err(FetchError::Expired));
        let forbidden = r#"{ "error": { "type": "permission_error" } }"#;
        assert_eq!(read(403, forbidden), Err(FetchError::Failed("HTTP 403 permission_error".into())));
        for (status, body) in [(200, "<html>"), (200, "{}"), (302, ""), (500, "")] {
            assert!(matches!(read(status, body), Err(FetchError::Failed(_))), "{status}");
        }
    }
}
