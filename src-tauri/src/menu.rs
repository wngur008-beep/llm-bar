//! 막대의 우클릭 메뉴와 트레이 아이콘. 메뉴 내용은 같다.

use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};

use crate::options;
use crate::poller::Poller;
use crate::settings::{Settings, SettingsStore};

const REFRESH: &str = "refresh";
const OPTIONS: &str = "options";
const LOCK: &str = "lock";
const SHOW_BAR: &str = "show-bar";
const QUIT: &str = "quit";
const TRAY: &str = "tray";

/// 새로 만들 때마다 체크 표시가 항상 현재 설정과 같다.
pub fn build(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let Settings { locked, hidden, .. } = app.state::<SettingsStore>().get();
    Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, REFRESH, "새로고침", true, None::<&str>)?,
            &MenuItem::with_id(app, OPTIONS, "설정", true, None::<&str>)?,
            &CheckMenuItem::with_id(app, SHOW_BAR, "막대 표시", true, !hidden, None::<&str>)?,
            &CheckMenuItem::with_id(app, LOCK, "위치 잠금", true, locked, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, QUIT, "종료", true, None::<&str>)?,
        ],
    )
}

/// 막대가 숨어 있어도 앱을 다룰 수 있게 한다.
pub fn add_tray(app: &AppHandle) -> tauri::Result<()> {
    let icon = app.default_window_icon().cloned().ok_or(tauri::Error::WindowNotFound)?;
    TrayIconBuilder::with_id(TRAY).icon(icon).tooltip("Claude Bar").menu(&build(app)?).build(app)?;
    Ok(())
}

/// 막대의 메뉴는 열 때마다 만들지만 트레이의 메뉴는 붙여 두므로 바뀌면 갈아 끼운다.
fn change(app: &AppHandle, change: impl FnOnce(&mut Settings)) {
    app.state::<SettingsStore>().update(change);
    if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY), build(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

pub fn on_event(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        REFRESH => app.state::<Poller>().refresh(),
        OPTIONS => options::open(app),
        SHOW_BAR => change(app, |s| s.hidden = !s.hidden),
        LOCK => change(app, |s| s.locked = !s.locked),
        QUIT => app.exit(0),
        _ => {}
    }
}
