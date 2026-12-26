//! 화면에 보여 줄 사용량.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// 한도 하나. 응답에 없는 한도는 None으로 두고 화면에서 숨긴다.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    pub used_percent: f64,
    /// 초기화 시각(epoch ms).
    pub resets_at: Option<i64>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub five_hour: Option<Limit>,
    pub seven_day: Option<Limit>,
}

/// 1단계 화면 확인용 가짜 값: (5시간 %, 초기화까지 분, 주간 %, 초기화까지 분).
const SAMPLES: [(f64, i64, f64, i64); 3] = [
    (42.0, 2 * 60 + 14, 38.0, 4 * 1440 + 300),
    (74.0, 48, 71.0, 23 * 60 + 5),
    (100.0, 4 * 60 + 59, 93.0, 6 * 1440),
];

static SAMPLE: AtomicUsize = AtomicUsize::new(0);

pub fn next_sample() {
    SAMPLE.fetch_add(1, Ordering::Relaxed);
}

pub fn current() -> Usage {
    let (five, five_min, week, week_min) = SAMPLES[SAMPLE.load(Ordering::Relaxed) % SAMPLES.len()];
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let limit = |used_percent, minutes| {
        Some(Limit { used_percent, resets_at: Some(now + minutes * 60_000) })
    };
    Usage { five_hour: limit(five, five_min), seven_day: limit(week, week_min) }
}
