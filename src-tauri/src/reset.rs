//! 받아 둔 한도 초기화를 쓰는 창. claude.ai의 사용량 설정을 그대로 띄운다.
//!
//! 서버는 이 앱이 직접 보내는 초기화 요청을 받지 않는다(ineligible_reason: surface).
//! 그래서 공식 화면을 열어 주고 초기화 버튼은 사용자가 누른다. 이 창만 claude.ai와
//! 로그인에 필요한 곳에 접속한다. 로그인 상태는 WebView2가 전용 폴더에 두고 앱은 읽지 않는다.

use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, WebviewWindowBuilder, WindowEvent};

use crate::detail;
use crate::poller::Poller;

const LABEL: &str = "reset";

#[tauri::command(async)]
pub fn open_reset(app: AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(LABEL) {
        window.unminimize()?;
        return window.set_focus();
    }
    let windows = &app.config().app.windows;
    let config = windows.iter().find(|w| w.label == LABEL).ok_or(tauri::Error::WindowNotFound)?;
    let window = WebviewWindowBuilder::from_config(&app, config)?
        // 접속 제한이 다른 막대와는 WebView2 폴더를 같이 쓸 수 없다.
        .data_directory(app.path().app_local_data_dir()?.join("claude.ai"))
        .background_color(detail::background())
        // Google 로그인은 새 창에서 한다.
        .on_new_window(|_, _| NewWindowResponse::Allow)
        // 주소창이 없으므로 어느 사이트인지 제목에 보여 준다.
        .on_page_load(|window, page| {
            let _ = window.set_title(page.url().host_str().unwrap_or_default());
        })
        .build()?;
    window.on_window_event(move |event| {
        // 초기화했을 수 있으니 닫으면 새 값을 받는다.
        if let WindowEvent::Destroyed = event {
            app.state::<Poller>().refresh();
        }
    });
    let size = window.inner_size()?;
    detail::place(&window, size.width as i32, size.height as i32)?;
    window.show()?;
    window.set_focus()
}
