//! 설정 창. 바꾸는 즉시 저장하고 적용한다.

use std::thread;

use tauri::{AppHandle, Manager, State, Theme, WebviewWindowBuilder};

use crate::poller::Poller;
use crate::settings::{Settings, SettingsStore};
use crate::{autostart, bar, detail, taskbar};

const LABEL: &str = "options";

pub fn open(app: &AppHandle) {
    let app = app.clone();
    // 메뉴를 처리하는 중에 웹뷰를 만들면 멈춘다. detail::toggle과 같다.
    thread::spawn(move || {
        if let Err(e) = show(&app) {
            eprintln!("설정 창을 열지 못했습니다: {e}");
        }
    });
}

fn show(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(LABEL) {
        window.unminimize()?;
        return window.set_focus();
    }
    let windows = &app.config().app.windows;
    let config = windows.iter().find(|w| w.label == LABEL).ok_or(tauri::Error::WindowNotFound)?;
    // 내용의 색은 작업표시줄을 따르므로 제목 표시줄도 맞춘다.
    let theme = if taskbar::is_light() { Theme::Light } else { Theme::Dark };
    let window = WebviewWindowBuilder::from_config(app, config)?
        .theme(Some(theme))
        .background_color(detail::background())
        .build()?;
    window.show()?;
    window.set_focus()
}

#[tauri::command]
pub fn settings(store: State<'_, SettingsStore>) -> Settings {
    store.get()
}

/// 저장된 결과를 돌려준다. 자동 시작을 바꾸지 못하면 그 항목만 이전 값으로 남는다.
#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    interval_minutes: u32,
    show_remaining: bool,
    chatgpt: bool,
    autostart: bool,
) -> Settings {
    let store = app.state::<SettingsStore>();
    let before = store.get();
    let mut applied = before.autostart;
    if autostart != before.autostart {
        match autostart::set(autostart) {
            Ok(()) => applied = autostart,
            Err(e) => eprintln!("자동 시작을 바꾸지 못했습니다: {e}"),
        }
    }
    store.update(|s| {
        s.interval_minutes = interval_minutes;
        s.show_remaining = show_remaining;
        s.chatgpt = chatgpt;
        s.autostart = applied;
    });
    let after = store.get();
    if after.interval() != before.interval() || after.chatgpt != before.chatgpt {
        // 새 주기는 다음 조회가 끝난 때부터 센다. 새로 켠 ChatGPT는 바로 조회한다.
        app.state::<Poller>().refresh();
    }
    bar::push_state(&app);
    after
}
