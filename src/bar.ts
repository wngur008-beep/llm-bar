import { invoke } from "@tauri-apps/api/core";
import {
  type BarState,
  drawMeter,
  FIVE_HOURS,
  type Latest,
  type Limit,
  noticeText,
  type Service,
  timeLeft,
  watchState,
  WEEK,
} from "./usage";

const bar = document.getElementById("bar")!;
let sentWidth = 0;

function renderLimit(root: HTMLElement, limit: Limit | null, period: number, showRemaining: boolean) {
  root.hidden = limit === null;
  if (limit === null) return;
  drawMeter(root, limit, period, showRemaining);
  const reset = root.querySelector<HTMLElement>(".reset")!;
  reset.hidden = limit.resetsAt === null;
  reset.textContent = limit.resetsAt === null ? "" : timeLeft(limit.resetsAt);
}

function renderService(service: Service, latest: Latest | null, showRemaining: boolean) {
  const root = document.getElementById(service)!;
  root.hidden = latest === null;
  if (latest === null) return;
  const part = (name: string) => root.querySelector<HTMLElement>(`.${name}`)!;
  root.classList.toggle("stale", latest.problem !== null);
  renderLimit(part("five-hour"), latest.usage?.fiveHour ?? null, FIVE_HOURS, showRemaining);
  renderLimit(part("seven-day"), latest.usage?.sevenDay ?? null, WEEK, showRemaining);
  const notice = part("notice");
  const text = noticeText(service, latest);
  // 두 서비스를 함께 보여 줄 때는 한 줄씩만 쓸 수 있다.
  notice.textContent = bar.classList.contains("two-rows") ? text.replace("\n", " · ") : text;
  notice.hidden = notice.textContent === "";
}

function render(state: BarState) {
  bar.classList.toggle("two-rows", state.chatgpt !== null);
  renderService("claude", state.claude, state.showRemaining);
  renderService("chatgpt", state.chatgpt, state.showRemaining);
  fitWindow();
}

/** 창 폭을 내용에 맞춘다. 배율까지 곱한 물리 픽셀로 보낸다. */
function fitWindow() {
  const width = Math.ceil(bar.getBoundingClientRect().width * devicePixelRatio);
  if (width === sentWidth) return;
  sentWidth = width;
  void invoke("resize_bar", { width });
}

void watchState(render);
// 배율이 바뀌면 같은 내용이라도 필요한 물리 폭이 달라진다.
addEventListener("resize", fitWindow);
