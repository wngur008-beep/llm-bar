// 릴리스 빌드에서 콘솔 창이 함께 뜨지 않게 한다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod bar;
mod chatgpt;
mod cost;
mod detail;
mod menu;
mod options;
mod placement;
mod poller;
mod reset;
mod settings;
mod taskbar;
mod usage;

use std::sync::Mutex;

use cost::CostLog;
use settings::SettingsStore;
use tauri::Manager;
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;

/// 이름 붙은 뮤텍스는 앱이 끝나면 Windows가 없앤다. 그때까지 일부러 닫지 않는다.
fn already_running() -> bool {
    let created = unsafe { CreateMutexW(None, false, w!("Local\\local.claude-bar")) };
    created.is_ok() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS
}

fn main() {
    if already_running() {
        return;
    }
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            bar::bar_state,
            bar::resize_bar,
            cost::cost,
            detail::show_detail,
            detail::close_detail,
            options::save_settings,
            options::settings,
            poller::refresh,
            reset::open_reset,
        ])
        .on_menu_event(menu::on_event)
        .setup(|app| {
            let path = app.path().app_config_dir()?.join("settings.json");
            let settings = SettingsStore::load(path);
            // 설치하거나 옮겨서 실행 파일의 경로가 달라졌을 수 있다.
            if settings.get().autostart {
                if let Err(e) = autostart::set(true) {
                    eprintln!("자동 시작을 등록하지 못했습니다: {e}");
                }
            }
            app.manage(settings);
            app.manage(Mutex::new(CostLog::default()));
            poller::start(app.handle());
            menu::add_tray(app.handle())?;
            let window = app.get_webview_window("bar").ok_or("막대 창이 없습니다")?;
            bar::attach(&window)
        })
        .run(tauri::generate_context!())
        .expect("LLM Bar를 실행하지 못했습니다");
}
