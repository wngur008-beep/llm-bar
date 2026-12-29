# LLM Bar

Windows 11 작업표시줄 위에 Claude와 ChatGPT 사용량을 보여 주는 가벼운 상태바입니다.

```text
Claude   5시간 42% · 2시간 14분 | 주간 38% · 4일
ChatGPT  5시간  3% · 4시간 24분 | 주간 12% · 6일
```

Anthropic이나 OpenAI가 만들거나 보증하는 앱이 아닙니다. 개인용으로 만들었습니다.

## 준비물

- Windows 11과 WebView2(Windows 11에는 기본으로 들어 있습니다)
- 터미널용 [Claude Code](https://code.claude.com/docs)를 설치하고 Claude 구독 계정으로 로그인한 상태.
  `claude` 명령이 PATH에 있어야 로그인이 만료됐을 때 자동으로 갱신됩니다.
- ChatGPT 사용량도 보려면 [Codex CLI](https://learn.chatgpt.com/docs/codex/cli)를 설치하고 ChatGPT 계정으로 로그인한 상태.
  `codex` 명령이 PATH에 있어야 합니다. 쓰지 않으면 설정에서 "ChatGPT 사용량 표시"를 끄세요.

## 설치와 실행

`src-tauri\target\release\bundle\nsis\LLM Bar_0.1.0_x64-setup.exe`를 실행합니다. 관리자 권한은 필요 없습니다.
서명하지 않은 파일이라 Windows가 "Windows의 PC 보호" 창을 띄울 수 있습니다.

지울 때는 Windows 설정의 "설치된 앱"에서 LLM Bar를 제거합니다.

## 쓰는 법

| 동작 | 결과 |
| --- | --- |
| 막대 왼쪽 클릭 | 상세 위젯: 초기화 시각, 적정 사용량, 사용 금액, 새로고침 |
| 막대 좌우로 끌기 | 위치 옮기기(위치 잠금이 꺼져 있을 때) |
| 막대 오른쪽 클릭, 트레이 아이콘 클릭 | 새로고침, 설정, 막대 표시, 위치 잠금, 종료 |

- 진행 막대는 사용한 양이 70% 이상이면 주황, 90% 이상이면 빨강입니다.
- 진행 막대의 세로선은 적정 사용량입니다. 초기화될 때까지 고르게 나눠 쓴다면 지금쯤 썼을 양입니다.
- 설정에서 갱신 주기(1~30분), 사용한 양/남은 양, ChatGPT 사용량 표시, Windows 시작 시 자동 실행을 바꿉니다.
- 위젯의 "세션 초기화"는 claude.ai의 사용량 설정을 앱 창으로 엽니다. 처음에는 로그인해야 하고,
  받아 둔 한도 초기화가 있을 때만 쓸 수 있습니다. 한 번 쓰면 되돌릴 수 없습니다.

## 개발과 빌드

Node.js 20 이상, Rust 1.94 이상(stable-msvc), Visual Studio C++ Build Tools가 필요합니다.

```powershell
npm install
npm run tauri dev      # 개발용 실행
npm run build          # 화면 타입 검사와 빌드
npm run tauri build    # 설치 파일 만들기
```

단위 테스트는 `npm run build`를 한 번 한 뒤 `src-tauri` 폴더에서 `cargo test`로 돌립니다.
ChatGPT 조회를 실제로 해 보려면 `cargo test -- --ignored`를 씁니다(Codex 로그인 필요).
앱이 켜져 있으면 실행 파일을 덮어쓸 수 없으니 먼저 종료하세요.

## 구조

화면은 바닐라 TypeScript, 나머지는 Rust(Tauri v2)입니다.

| 파일 | 하는 일 |
| --- | --- |
| `src-tauri/src/usage.rs` | Claude: 로그인 파일 읽기, 사용량 요청, 응답 해석, 만료된 로그인 갱신 |
| `src-tauri/src/chatgpt.rs` | ChatGPT: Codex에 사용량을 묻고 응답 해석 |
| `src-tauri/src/poller.rs` | 조회 시점과 실패했을 때의 대기 |
| `src-tauri/src/bar.rs` | 막대 창과 마우스 처리 |
| `src-tauri/src/taskbar.rs`, `placement.rs` | 작업표시줄 상태 읽기, 위치 계산 |
| `src-tauri/src/detail.rs`, `cost.rs` | 상세 위젯, 사용 금액 어림 |
| `src-tauri/src/options.rs`, `settings.rs`, `autostart.rs` | 설정 창, 저장, 자동 실행 |
| `src-tauri/src/menu.rs` | 오른쪽 클릭 메뉴와 트레이 아이콘 |
| `src-tauri/src/reset.rs` | claude.ai 창 |
| `bar.html`, `detail.html`, `options.html`, `src/` | 화면 |

## 데이터와 보안

- Claude 로그인 파일(`%USERPROFILE%\.claude\.credentials.json`, `CLAUDE_CONFIG_DIR`이 있으면 그 폴더)은 읽기만 합니다.
  토큰은 Rust 쪽에만 두고 화면, 로그, 설정 파일로 내보내지 않습니다.
- 토큰이 만료되면 Claude Code를 `claude -p "/usage"`로 창 없이 잠깐 실행해 스스로 갱신하게 합니다.
  모델을 부르지 않는 명령이라 사용량을 쓰지 않습니다. 갱신에 실패하면 10분 뒤에 다시 시도합니다.
- ChatGPT 사용량은 `codex app-server`를 창 없이 1초쯤 실행해 물어봅니다. 이 앱은 ChatGPT 토큰을 읽지 않습니다.
  OpenAI 서버에 접속하고 로그인을 갱신하는 일은 Codex가 합니다. 모델을 부르지 않아 사용량을 쓰지 않습니다.
- 앱이 직접 접속하는 곳은 `api.anthropic.com`뿐입니다. 예외로 "세션 초기화" 창은 claude.ai와 로그인에 필요한 곳에 접속합니다.
- 사용 금액은 이 PC의 Claude Code 기록(`projects` 폴더)에서 토큰 수를 세어 구합니다. 대화 내용은 보관하거나 보내지 않습니다.
- 설정은 `%APPDATA%\local.claude-bar\settings.json`에, claude.ai 창의 로그인 상태는
  `%LOCALAPPDATA%\local.claude-bar\claude.ai`에 저장됩니다.

## 알려진 한계

- 사용량 조회 주소는 공개 문서로 보장된 API가 아니라서 예고 없이 바뀌거나 막힐 수 있습니다.
- ChatGPT 쪽 값은 Codex와 함께 쓰는 5시간, 주간 한도입니다. 채팅 메시지 한도는 나오지 않습니다.
- `codex app-server`는 Codex가 실험 기능으로 표시한 것이라 Codex를 업데이트하면 형식이 바뀔 수 있습니다.
- 사용 금액과 "세션 초기화"는 Claude만 됩니다.
- 사용 금액은 실제 청구액이 아니라 API 요금으로 환산한 어림값입니다. 이 PC의 Claude Code 사용분만 세고,
  환율(1달러 = 1,335원)과 모델별 요금표는 코드에 고정돼 있습니다.
- 마지막 값은 저장하지 않으므로 앱을 켠 직후에는 조회가 끝날 때까지 값이 없습니다.
- 주 모니터의 가로 작업표시줄에만 뜹니다. 전체 화면 앱이 있거나 작업표시줄이 숨으면 막대도 숨습니다.
- 시작 메뉴 같은 Windows 화면이 막대를 잠시 가릴 수 있습니다.
- WebView2를 쓰므로 메모리를 약 170MB 쓰고, claude.ai 창을 여는 동안에는 약 830MB까지 늘어납니다.
- Anthropic은 다른 개발자의 앱이 Claude.ai 로그인을 제공하는 것을
  [허용하지 않습니다](https://code.claude.com/docs/en/legal-and-compliance).
  이 앱을 다른 사람에게 나눠 주려면 "세션 초기화" 창을 빼는 편이 안전합니다.

## 라이선스 고지

일부 코드는 [Pane](https://github.com/ItsJazii/pane)(MIT)에서 옮겨 왔습니다. 전문은
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)에 있습니다.
