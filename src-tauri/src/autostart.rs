//! Windows에 로그인할 때 자동으로 실행되게 한다.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ,
};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// 설치 파일이 앱을 지울 때 함께 지우도록 productName과 같은 이름을 쓴다.
const VALUE: PCWSTR = w!("Claude Bar");

pub fn set(on: bool) -> Result<(), String> {
    let result = if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // 경로에 빈칸이 있어도 한 덩어리로 읽히게 따옴표로 감싼다.
        let command = HSTRING::from(format!("\"{}\"", exe.display()));
        let bytes = (command.len() + 1) * size_of::<u16>();
        unsafe {
            let data = Some(command.as_ptr().cast());
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, REG_SZ.0, data, bytes as u32)
        }
    } else {
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE) } {
            ERROR_FILE_NOT_FOUND => return Ok(()),
            result => result,
        }
    };
    result.ok().map_err(|e| e.to_string())
}
