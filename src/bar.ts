import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

interface Limit {
  usedPercent: number;
  /** 초기화 시각(epoch ms). */
  resetsAt: number | null;
}

interface BarState {
  /** 마지막으로 조회에 성공한 값. */
  usage: { fiveHour: Limit | null; sevenDay: Limit | null } | null;
  /** 마지막 조회가 실패한 이유. */
  problem: "signIn" | "failed" | null;
  lightTaskbar: boolean;
}

const bar = document.getElementById("bar")!;
const notice = document.getElementById("notice")!;
let state: BarState | undefined;
let sentWidth = 0;

/** 남은 시간은 초기화 시각과 PC 시계만으로 계산한다. */
function timeLeft(resetsAt: number): string {
  const minutes = Math.max(0, Math.ceil((resetsAt - Date.now()) / 60_000));
  const hours = Math.floor(minutes / 60);
  if (hours >= 24) return `${Math.floor(hours / 24)}일`;
  if (hours === 0) return `${minutes}분`;
  return minutes % 60 === 0 ? `${hours}시간` : `${hours}시간 ${minutes % 60}분`;
}

function renderLimit(id: string, limit: Limit | null) {
  const root = document.getElementById(id)!;
  root.hidden = limit === null;
  if (limit === null) return;

  // 색 기준은 화면에 보이는 숫자와 같은 값을 쓴다.
  const percent = Math.round(limit.usedPercent);
  root.dataset.level = percent >= 90 ? "high" : percent >= 70 ? "warn" : "normal";
  root.querySelector(".percent")!.textContent = `${percent}%`;
  root.querySelector<HTMLElement>(".fill")!.style.width = `${Math.min(percent, 100)}%`;

  const reset = root.querySelector<HTMLElement>(".reset")!;
  reset.hidden = limit.resetsAt === null;
  reset.textContent = limit.resetsAt === null ? "" : timeLeft(limit.resetsAt);
}

/** 값 옆에 붙이는 안내. 보여 줄 값이 없으면 안내만 나온다. */
function noticeText({ usage, problem }: BarState): string {
  if (problem === null) return usage ? "" : "불러오는 중…";
  if (problem === "failed") return usage ? "오래된 값" : "사용량을 가져오지 못했습니다";
  const hint = "Claude Code를 한 번 실행해 주세요";
  return usage ? `오래된 값\n${hint}` : hint;
}

function render() {
  if (!state) return;
  document.documentElement.dataset.theme = state.lightTaskbar ? "light" : "dark";
  bar.classList.toggle("stale", state.problem !== null);
  renderLimit("five-hour", state.usage?.fiveHour ?? null);
  renderLimit("seven-day", state.usage?.sevenDay ?? null);
  notice.textContent = noticeText(state);
  notice.hidden = notice.textContent === "";
  fitWindow();
}

/** 창 폭을 내용에 맞춘다. 배율까지 곱한 물리 픽셀로 보낸다. */
function fitWindow() {
  const width = Math.ceil(bar.getBoundingClientRect().width * devicePixelRatio);
  if (width === sentWidth) return;
  sentWidth = width;
  void invoke("resize_bar", { width });
}

await listen<BarState>("bar-state", (event) => {
  state = event.payload;
  render();
});
// 기다리는 사이에 이벤트가 먼저 왔으면 그쪽이 최신이다.
const initial = await invoke<BarState>("bar_state");
state ??= initial;
render();

setInterval(render, 10_000);
// 배율이 바뀌면 같은 내용이라도 필요한 물리 폭이 달라진다.
addEventListener("resize", fitWindow);
