// 릴리스 빌드에서 콘솔 창이 함께 뜨지 않게 한다.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bar;
mod cost;
mod detail;
mod menu;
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

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            bar::bar_state,
            bar::resize_bar,
            cost::cost,
            detail::show_detail,
            detail::close_detail,
            poller::refresh,
            reset::open_reset,
        ])
        .on_menu_event(menu::on_event)
        .setup(|app| {
            let path = app.path().app_config_dir()?.join("settings.json");
            app.manage(SettingsStore::load(path));
            app.manage(Mutex::new(CostLog::default()));
            poller::start(app.handle());
            let window = app.get_webview_window("bar").ok_or("막대 창이 없습니다")?;
            bar::attach(&window)
        })
        .run(tauri::generate_context!())
        .expect("Claude Bar를 실행하지 못했습니다");
}
