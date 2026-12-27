import { invoke } from "@tauri-apps/api/core";
import {
  type BarState,
  drawMeter,
  FIVE_HOURS,
  type Limit,
  noticeText,
  timeLeft,
  watchState,
  WEEK,
} from "./usage";

const bar = document.getElementById("bar")!;
const notice = document.getElementById("notice")!;
let sentWidth = 0;

function renderLimit(id: string, limit: Limit | null, period: number, showRemaining: boolean) {
  const root = document.getElementById(id)!;
  root.hidden = limit === null;
  if (limit === null) return;
  drawMeter(root, limit, period, showRemaining);
  const reset = root.querySelector<HTMLElement>(".reset")!;
  reset.hidden = limit.resetsAt === null;
  reset.textContent = limit.resetsAt === null ? "" : timeLeft(limit.resetsAt);
}

function render(state: BarState) {
  bar.classList.toggle("stale", state.problem !== null);
  renderLimit("five-hour", state.usage?.fiveHour ?? null, FIVE_HOURS, state.showRemaining);
  renderLimit("seven-day", state.usage?.sevenDay ?? null, WEEK, state.showRemaining);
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

void watchState(render);
// 배율이 바뀌면 같은 내용이라도 필요한 물리 폭이 달라진다.
addEventListener("resize", fitWindow);
