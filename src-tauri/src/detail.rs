//! 막대를 누르면 작업표시줄 위에 뜨는 상세 위젯.
//!
//! 숨겨 둔 창도 메모리를 쓰므로 열 때 만들고 닫을 때 없앤다. 막대의 소유 창이라서
//! 작업표시줄 버튼은 생기지 않는다.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread;

use tauri::window::Color;
use tauri::{AppHandle, Manager, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, SetForegroundWindow, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
};

use crate::placement::popup_origin;
use crate::taskbar::{self, primary_monitor, window_rect};

const LABEL: &str = "detail";
/// 위젯을 열 때 쓰던 창(HWND).
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);

pub fn toggle(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        close_detail(window);
        return;
    }
    PREVIOUS.store(unsafe { GetForegroundWindow() }.0 as isize, Ordering::Relaxed);
    let app = app.clone();
    // WebView2는 메시지가 돌아야 만들어진다. 막대가 메시지를 처리하는 중에 만들면 멈춘다.
    thread::spawn(move || {
        if let Err(e) = open(&app) {
            eprintln!("상세 위젯을 열지 못했습니다: {e}");
        }
    });
}

/// 화면이 그려지기 전에 흰 바탕이 번쩍이지 않게 하는 창 바탕색. detail.css의 바탕색과 같다.
pub fn background() -> Color {
    if taskbar::is_light() { Color(249, 249, 249, 255) } else { Color(44, 44, 44, 255) }
}

fn open(app: &AppHandle) -> tauri::Result<()> {
    let windows = &app.config().app.windows;
    let config = windows.iter().find(|w| w.label == LABEL).ok_or(tauri::Error::WindowNotFound)?;
    let window = WebviewWindowBuilder::from_config(app, config)?.background_color(background()).build()?;
    let opened = window.clone();
    window.on_window_event(move |event| {
        // 바깥을 누르면 닫는다. 창을 만드는 동안 웹뷰가 포커스를 잡았다 놓으면 보이기도 전에
        // 닫히므로, 설정에서 focus를 끄고 띄운 다음에 한 번만 잡는다.
        if let WindowEvent::Focused(false) = event {
            close_detail(opened.clone());
        }
    });
    Ok(())
}

/// 화면이 잰 내용 크기(물리 픽셀)에 맞춰 막대 위에 띄운다.
#[tauri::command]
pub fn show_detail(window: WebviewWindow, width: i32, height: i32) -> tauri::Result<()> {
    place(&window, width, height)?;
    window.show()?;
    window.set_focus()
}

/// 내용 크기가 `width` x `height`(물리 픽셀)가 되게 막대 위에 놓는다.
pub fn place(window: &WebviewWindow, width: i32, height: i32) -> tauri::Result<()> {
    let bar = window.get_webview_window("bar").ok_or(tauri::Error::WindowNotFound)?.hwnd()?;
    if let (Some(rect), Some(monitor)) = (window_rect(bar), primary_monitor()) {
        let (left, top) = popup_origin(rect, monitor, (width, height), unsafe { GetDpiForWindow(bar) });
        // 창 둘레에는 그림자를 그리는 보이지 않는 테두리가 있다. 내용이 잘리지 않게 그만큼 넓힌다.
        let (outer, inner) = (window.outer_size()?, window.inner_size()?);
        let (corner, content) = (window.outer_position()?, window.inner_position()?);
        let _ = unsafe {
            SetWindowPos(
                window.hwnd()?,
                None,
                left - (content.x - corner.x),
                top - (content.y - corner.y),
                width + (outer.width - inner.width) as i32,
                height + (outer.height - inner.height) as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }
    Ok(())
}

#[tauri::command]
pub fn close_detail(window: WebviewWindow) {
    // 그냥 없애면 소유 창인 막대가 포커스를 받는다. 쓰던 창에 돌려준다.
    if window.hwnd().is_ok_and(|hwnd| hwnd == unsafe { GetForegroundWindow() }) {
        let previous = HWND(PREVIOUS.load(Ordering::Relaxed) as *mut _);
        let _ = unsafe { SetForegroundWindow(previous) };
    }
    let _ = window.destroy();
}
