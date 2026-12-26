import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  type BarState,
  drawMeter,
  FIVE_HOURS,
  type Limit,
  MINUTE,
  noticeText,
  pace,
  timeLeft,
  watchState,
  WEEK,
} from "./usage";

interface Cost {
  /** 한도별로 이번 구간에 쓴 금액(원). */
  fiveHour: number | null;
  sevenDay: number | null;
  /** 요금을 모르는 모델이 있어 실제보다 적게 나온다. */
  incomplete: boolean;
  wonPerDollar: number;
}

const element = (id: string) => document.getElementById(id)!;
const main = element("detail");
const refresh = element("refresh") as HTMLButtonElement;
const template = element("limit") as HTMLTemplateElement;

const clock = new Intl.DateTimeFormat("ko-KR", { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
const date = new Intl.DateTimeFormat("ko-KR", { month: "long", day: "numeric", weekday: "short" });
/** 어림값이므로 앞의 세 자리만 살린다. */
const won = new Intl.NumberFormat("ko-KR", { maximumSignificantDigits: 3 });

let current: BarState;
let cost: Cost | undefined;
/** `cost`를 구할 때 쓴 사용량을 받은 시각. */
let costOf: number | null | undefined;
let sentSize = "";

/** PC의 현지 시각. 몇 초 어긋난 값이 와도 15:39처럼 보이지 않게 가까운 분으로 맞춘다. */
function when(time: number): string {
  const at = new Date(Math.round(time / MINUTE) * MINUTE);
  const today = new Date();
  const tomorrow = new Date(today.getFullYear(), today.getMonth(), today.getDate() + 1);
  const sameDay = (day: Date) => day.toDateString() === at.toDateString();
  const day = sameDay(today) ? "오늘" : sameDay(tomorrow) ? "내일" : date.format(at);
  return `${day} ${clock.format(at)}`;
}

function paceText(usedPercent: number, ideal: number): string {
  const gap = Math.round(usedPercent) - Math.round(ideal);
  const verdict = gap > 0 ? ` (${gap}%p 초과)` : gap < 0 ? ` (${-gap}%p 여유)` : "";
  return `지금 ${Math.round(ideal)}%${verdict}`;
}

function costText(value: number | null | undefined): string | null {
  if (cost === undefined) return "계산 중…";
  return typeof value === "number" ? `약 ${won.format(Math.round(value))}원` : null;
}

function limitSection(title: string, limit: Limit, period: number, spent: string | null) {
  const root = template.content.firstElementChild!.cloneNode(true) as HTMLElement;
  root.querySelector(".title")!.textContent = title;
  drawMeter(root, limit, period);

  const { usedPercent, resetsAt } = limit;
  const row = (name: string, value: string | null) => {
    const line = root.querySelector<HTMLElement>(`.${name}`)!;
    line.hidden = value === null;
    line.querySelector("dd")!.textContent = value;
  };
  row("reset", resetsAt === null ? null : `${when(resetsAt)} (${timeLeft(resetsAt)} 남음)`);
  row("ideal", resetsAt === null ? null : paceText(usedPercent, pace(resetsAt, period)));
  row("cost", resetsAt === null ? null : spent);
  return root;
}

function showText(id: string, text: string) {
  element(id).textContent = text;
  element(id).hidden = text === "";
}

function extraText(usage: BarState["usage"]): string {
  if (!usage?.extra) return "";
  const { used, monthlyLimit, currency } = usage.extra;
  const money = new Intl.NumberFormat("ko-KR", { style: "currency", currency });
  const limit = monthlyLimit === null ? "" : ` / ${money.format(monthlyLimit)}`;
  return `추가 사용량 ${money.format(used)}${limit}`;
}

/** 금액이 늦게 와도 창 높이가 바뀌지 않게, 계산하는 동안에도 같은 줄 수로 보여 준다. */
function basisText(): string {
  const rate = cost ? `(1달러 = ${cost.wonPerDollar.toLocaleString("ko-KR")}원)` : "";
  const missing = cost?.incomplete ? " 요금을 모르는 모델은 뺐습니다." : "";
  return `금액은 이 PC의 Claude Code 기록을 API 요금${rate}으로 환산한 어림값이며 실제 청구액이 아닙니다.${missing}`;
}

function render(state: BarState) {
  current = state;
  if (state.updatedAt !== costOf) {
    costOf = state.updatedAt;
    void invoke<Cost>("cost").then((result) => {
      cost = result;
      // 계산하는 사이에 새 상태가 왔을 수 있다.
      render(current);
    });
  }
  const { usage, updatedAt } = state;
  main.classList.toggle("stale", state.problem !== null);
  showText("plan", usage?.plan ?? "");
  showText("notice", noticeText(state));

  const sections: HTMLElement[] = [];
  if (usage?.fiveHour) {
    sections.push(limitSection("5시간", usage.fiveHour, FIVE_HOURS, costText(cost?.fiveHour)));
  }
  if (usage?.sevenDay) {
    sections.push(limitSection("주간", usage.sevenDay, WEEK, costText(cost?.sevenDay)));
  }
  for (const { model, limit } of usage?.models ?? []) {
    sections.push(limitSection(`주간 · ${model}`, limit, WEEK, null));
  }
  element("limits").replaceChildren(...sections);
  element("limits").hidden = sections.length === 0;

  showText("extra", extraText(usage));
  showText("basis", sections.length === 0 ? "" : basisText());
  element("updated").textContent = updatedAt === null ? "" : `${clock.format(updatedAt)} 갱신`;
  fitWindow();
}

/** 창을 내용에 맞춘다. 처음 부를 때 창이 나타난다. */
function fitWindow() {
  const { width, height } = main.getBoundingClientRect();
  const size = {
    width: Math.ceil(width * devicePixelRatio),
    height: Math.ceil(height * devicePixelRatio),
  };
  const key = `${size.width}x${size.height}`;
  if (key === sentSize) return;
  sentSize = key;
  void invoke("show_detail", size);
}

refresh.addEventListener("click", () => {
  // 직전 조회에서 30초가 안 지났으면 결과가 올 때까지 조금 걸린다.
  refresh.disabled = true;
  refresh.textContent = "조회 중…";
  void invoke("refresh");
});
void listen("bar-state", () => {
  refresh.disabled = false;
  refresh.textContent = "새로고침";
});
element("open-reset").addEventListener("click", () => void invoke("open_usage_page"));
addEventListener("keydown", (event) => {
  if (event.key === "Escape") void invoke("close_detail");
});
addEventListener("contextmenu", (event) => event.preventDefault());
addEventListener("resize", fitWindow);
void watchState(render);
