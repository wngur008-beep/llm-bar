//! 막대의 우클릭 메뉴.

use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::{AppHandle, Manager, Wry};

use crate::poller::Poller;
use crate::settings::SettingsStore;

const REFRESH: &str = "refresh";
const LOCK: &str = "lock";
const QUIT: &str = "quit";

/// 열 때마다 새로 만들어 체크 표시가 항상 현재 설정과 같다.
pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let locked = app.state::<SettingsStore>().get().locked;
    Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, REFRESH, "새로고침", true, None::<&str>)?,
            &CheckMenuItem::with_id(app, LOCK, "위치 잠금", true, locked, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, QUIT, "종료", true, None::<&str>)?,
        ],
    )
}

pub fn on_event(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        REFRESH => app.state::<Poller>().refresh(),
        LOCK => app.state::<SettingsStore>().update(|s| s.locked = !s.locked),
        QUIT => app.exit(0),
        _ => {}
    }
}
