//! 사용량을 언제 조회할지 정하고 마지막 결과를 보관한다.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Manager, State};
use ureq::Agent;

use crate::bar;
use crate::chatgpt;
use crate::settings::SettingsStore;
use crate::usage::{self, FetchError, Usage};

/// 수동 새로고침을 연달아 눌러도 조회 사이에 두는 간격.
const MIN_GAP: Duration = Duration::from_secs(30);
/// 요청이 제한됐는데 서버가 대기 시간을 알려 주지 않았을 때.
const RATE_LIMIT_WAIT: Duration = Duration::from_secs(5 * 60);
/// 그 밖의 이유로 실패했을 때.
const RETRY_WAIT: Duration = Duration::from_secs(60);
/// 로그인이 아예 풀렸으면 갱신해도 소용없으니 Claude Code를 자주 실행하지 않는다.
const RENEW_GAP: Duration = Duration::from_secs(10 * 60);
/// 절전 중에는 대기 시간이 흐르지 않는다. 깨어난 뒤 바로 알아채도록 나눠서 기다린다.
const CLOCK_CHECK: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Problem {
    SignIn,
    Failed,
}

/// 조회에 실패해도 마지막 정상 값은 남겨 둔다.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Latest {
    pub usage: Option<Usage>,
    problem: Option<Problem>,
    /// `usage`를 받은 시각(epoch ms).
    updated_at: Option<i64>,
}

impl Latest {
    fn record(&mut self, result: Result<Usage, FetchError>, now: i64) {
        match result {
            Ok(usage) => {
                *self = Self { usage: Some(usage), problem: None, updated_at: Some(now) };
            }
            Err(FetchError::SignIn) => self.problem = Some(Problem::SignIn),
            Err(_) => self.problem = Some(Problem::Failed),
        }
    }
}

struct Schedule {
    next: Instant,
    /// 수동 새로고침으로 앞당길 수 있는 한계.
    earliest: Instant,
}

impl Schedule {
    fn after(result: &Result<Usage, FetchError>, interval: Duration, now: Instant) -> Self {
        let (wait, gap) = match result {
            Ok(_) => (interval, MIN_GAP),
            Err(FetchError::RateLimited(told)) => {
                let wait = told.unwrap_or(RATE_LIMIT_WAIT).max(MIN_GAP);
                (wait, wait)
            }
            Err(_) => (RETRY_WAIT, MIN_GAP),
        };
        Self { next: now + wait, earliest: now + gap }
    }

    fn refresh(&mut self) {
        self.next = self.earliest;
    }
}

/// 서비스 하나의 마지막 결과. 하나가 실패하거나 늦어도 다른 쪽에 영향이 없게 따로 조회한다.
pub struct Feed {
    latest: Mutex<Latest>,
    requests: Sender<()>,
}

impl Feed {
    fn new() -> (Self, Receiver<()>) {
        let (requests, received) = mpsc::channel();
        (Self { latest: Mutex::default(), requests }, received)
    }

    pub fn latest(&self) -> Latest {
        self.latest.lock().unwrap().clone()
    }
}

pub struct Poller {
    pub claude: Feed,
    pub chatgpt: Feed,
}

impl Poller {
    /// 지금 조회할 수 없으면 할 수 있을 때까지 미뤘다가 조회한다.
    pub fn refresh(&self) {
        for feed in [&self.claude, &self.chatgpt] {
            let _ = feed.requests.send(());
        }
    }
}

#[tauri::command]
pub fn refresh(poller: State<'_, Poller>) {
    poller.refresh();
}

pub fn start(app: &AppHandle) {
    let (claude, claude_requests) = Feed::new();
    let (chatgpt, chatgpt_requests) = Feed::new();
    app.manage(Poller { claude, chatgpt });

    let handle = app.clone();
    thread::spawn(move || {
        let client = usage::client();
        let mut renewed = None;
        loop {
            let result = fetch_claude(&client, &mut renewed);
            finish(&handle, |poller| &poller.claude, result, &claude_requests);
        }
    });
    let handle = app.clone();
    thread::spawn(move || loop {
        // 꺼져 있으면 설정이 바뀔 때까지 기다린다. 바뀌면 새로고침 요청이 온다.
        while !handle.state::<SettingsStore>().get().chatgpt {
            let _ = chatgpt_requests.recv();
        }
        finish(&handle, |poller| &poller.chatgpt, chatgpt::fetch(), &chatgpt_requests);
    });
}

fn may_renew(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now - last >= RENEW_GAP)
}

/// 로그인이 만료됐으면 갱신하고 한 번 더 조회한다.
fn fetch_claude(client: &Agent, renewed: &mut Option<Instant>) -> Result<Usage, FetchError> {
    let result = usage::fetch(client);
    if result != Err(FetchError::SignIn) || !may_renew(*renewed, Instant::now()) {
        return result;
    }
    *renewed = Some(Instant::now());
    match usage::renew_sign_in() {
        Ok(()) => usage::fetch(client),
        Err(e) => {
            eprintln!("로그인을 갱신하지 못했습니다: {e}");
            result
        }
    }
}

/// 결과를 보관해 화면에 알리고, 다음 조회 시각까지 기다린다.
fn finish(
    app: &AppHandle,
    feed: fn(&Poller) -> &Feed,
    result: Result<Usage, FetchError>,
    requests: &Receiver<()>,
) {
    if let Err(e) = &result {
        eprintln!("사용량을 조회하지 못했습니다: {e:?}");
    }
    let mut schedule = Schedule::after(&result, app.state::<SettingsStore>().get().interval(), Instant::now());
    feed(&app.state::<Poller>()).latest.lock().unwrap().record(result, usage::now_ms());
    bar::push_state(app);

    while let Some(left) = schedule.next.checked_duration_since(Instant::now()) {
        if requests.recv_timeout(left.min(CLOCK_CHECK)).is_ok() {
            schedule.refresh();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage() -> Usage {
        Usage { plan: None, five_hour: None, seven_day: None, models: vec![], extra: None, resets: None }
    }

    /// 조회가 끝난 뒤 다음 조회까지의 초: (그냥 두면, 바로 새로고침을 누르면).
    fn waits(result: Result<Usage, FetchError>) -> (u64, u64) {
        let now = Instant::now();
        let mut schedule = Schedule::after(&result, Duration::from_secs(720), now);
        let regular = (schedule.next - now).as_secs();
        schedule.refresh();
        (regular, (schedule.next - now).as_secs())
    }

    #[test]
    fn polls_at_the_chosen_interval_and_refreshes_at_most_every_thirty_seconds() {
        assert_eq!(waits(Ok(usage())), (720, 30));
    }

    #[test]
    fn a_rate_limit_holds_back_manual_refreshes_too() {
        let limited = |secs: Option<u64>| waits(Err(FetchError::RateLimited(secs.map(Duration::from_secs))));
        assert_eq!(limited(Some(3600)), (3600, 3600));
        assert_eq!(limited(None), (300, 300));
        assert_eq!(limited(Some(1)), (30, 30));
    }

    #[test]
    fn other_failures_are_retried_after_a_minute() {
        assert_eq!(waits(Err(FetchError::SignIn)), (60, 30));
        assert_eq!(waits(Err(FetchError::Failed("offline".into()))), (60, 30));
    }

    #[test]
    fn the_sign_in_is_renewed_at_most_every_ten_minutes() {
        let last = Instant::now();
        assert!(may_renew(None, last));
        assert!(!may_renew(Some(last), last + Duration::from_secs(599)));
        assert!(may_renew(Some(last), last + Duration::from_secs(600)));
    }

    #[test]
    fn a_failure_keeps_the_last_good_values() {
        let mut latest = Latest::default();
        latest.record(Err(FetchError::Failed("offline".into())), 1);
        let failed = Some(Problem::Failed);
        assert_eq!(latest, Latest { usage: None, problem: failed, updated_at: None });

        latest.record(Ok(usage()), 2);
        let good = Latest { usage: Some(usage()), problem: None, updated_at: Some(2) };
        assert_eq!(latest, good);

        latest.record(Err(FetchError::RateLimited(None)), 3);
        assert_eq!(latest, Latest { problem: failed, ..good.clone() });
        latest.record(Err(FetchError::SignIn), 4);
        assert_eq!(latest, Latest { problem: Some(Problem::SignIn), ..good });
    }
}
