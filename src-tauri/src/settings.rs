//! 설정을 JSON 파일 하나로 읽고 쓴다.

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// 막대의 가로 위치. 0.0은 작업표시줄 왼쪽 끝, 1.0은 알림 영역 바로 왼쪽.
    pub position: f64,
    /// 켜면 막대를 끌어 옮길 수 없다.
    pub locked: bool,
    /// 켜면 막대를 띄우지 않는다. 트레이 메뉴에서 다시 켤 수 있다.
    pub hidden: bool,
    pub interval_minutes: u32,
    /// 켜면 사용한 양 대신 남은 양을 보여 준다.
    pub show_remaining: bool,
    /// 끄면 ChatGPT 사용량을 조회하지도 보여 주지도 않는다.
    pub chatgpt: bool,
    pub autostart: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            position: 1.0,
            locked: false,
            hidden: false,
            interval_minutes: 5,
            show_remaining: false,
            chatgpt: true,
            autostart: false,
        }
    }
}

impl Settings {
    /// 파일을 직접 고쳐 범위를 벗어난 값이 있어도 1~30분을 지킨다.
    pub fn interval(&self) -> Duration {
        Duration::from_secs(u64::from(self.interval_minutes.clamp(1, 30)) * 60)
    }
}

pub struct SettingsStore {
    path: PathBuf,
    current: Mutex<Settings>,
}

impl SettingsStore {
    /// 파일이 없거나 읽을 수 없으면 기본값으로 시작한다.
    pub fn load(path: PathBuf) -> Self {
        let current = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self { path, current: Mutex::new(current) }
    }

    pub fn get(&self) -> Settings {
        *self.current.lock().unwrap()
    }

    pub fn update(&self, change: impl FnOnce(&mut Settings)) {
        let mut current = self.current.lock().unwrap();
        change(&mut current);
        if let Err(e) = self.write(&current) {
            eprintln!("설정을 저장하지 못했습니다: {e}");
        }
    }

    /// 쓰다가 꺼져도 기존 파일이 깨지지 않도록 임시 파일을 쓴 뒤 바꿔치기한다.
    fn write(&self, settings: &Settings) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = self.path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_string_pretty(settings)?)?;
        fs::rename(&temp, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("llm-bar-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir.join("settings.json")
    }

    #[test]
    fn changes_are_read_back_after_a_restart() {
        let path = temp_file("roundtrip");
        SettingsStore::load(path.clone()).update(|s| {
            s.position = 0.25;
            s.locked = true;
            s.interval_minutes = 12;
            s.show_remaining = true;
            s.chatgpt = false;
        });
        let expected = Settings {
            position: 0.25,
            locked: true,
            interval_minutes: 12,
            show_remaining: true,
            chatgpt: false,
            ..Default::default()
        };
        assert_eq!(SettingsStore::load(path.clone()).get(), expected);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn the_interval_stays_between_one_and_thirty_minutes() {
        let seconds = |interval_minutes| {
            Settings { interval_minutes, ..Default::default() }.interval().as_secs()
        };
        assert_eq!(Settings::default().interval().as_secs(), 300);
        assert_eq!([0, 1, 30, 31, u32::MAX].map(seconds), [60, 60, 1800, 1800, 1800]);
    }

    #[test]
    fn missing_broken_or_partial_files_use_defaults() {
        let path = temp_file("defaults");
        assert_eq!(SettingsStore::load(path.clone()).get(), Settings::default());

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{ broken").unwrap();
        assert_eq!(SettingsStore::load(path.clone()).get(), Settings::default());

        fs::write(&path, r#"{ "locked": true, "unknown": 1 }"#).unwrap();
        assert_eq!(SettingsStore::load(path.clone()).get(), Settings { locked: true, ..Default::default() });
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
