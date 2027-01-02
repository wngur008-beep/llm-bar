import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import {
  type BarState,
  drawMeter,
  FIVE_HOURS,
  type Latest,
  type Limit,
  MINUTE,
  noticeText,
  pace,
  type Service,
  timeLeft,
  watchState,
  WEEK,
} from "./usage";

/** Claude만 구한다. */
interface Cost {
  /** 한도별로 이번 구간에 쓴 금액(원). */
  fiveHour: number | null;
  sevenDay: number | null;
  /** 요금을 모르는 모델이 있어 실제보다 적게 나온다. */
  incomplete: boolean;
}

const element = (id: string) => document.getElementById(id)!;
const main = element("detail");
const refresh = element("refresh") as HTMLButtonElement;
const signIn = element("sign-in") as HTMLButtonElement;
const template = element("limit") as HTMLTemplateElement;

const clock = new Intl.DateTimeFormat("ko-KR", { hour: "2-digit", minute: "2-digit", hourCycle: "h23" });
const date = new Intl.DateTimeFormat("ko-KR", { month: "long", day: "numeric", weekday: "short" });
/** 어림값이므로 앞의 세 자리만 살린다. */
const won = new Intl.NumberFormat("ko-KR", { maximumSignificantDigits: 3 });

let current: BarState;
let cost: Cost | undefined;
/** `cost`를 구할 때 쓴 Claude 사용량을 받은 시각. */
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
  const shown = Math.round(ideal);
  return `지금 ${current.showRemaining ? 100 - shown : shown}%${verdict}`;
}

function costText(value: number | null | undefined): string | null {
  if (cost === undefined) return "계산 중…";
  if (typeof value !== "number") return null;
  return `약 ${won.format(Math.round(value))}원${cost.incomplete ? " 이상" : ""}`;
}

function limitSection(title: string, limit: Limit, period: number, spent: string | null) {
  const root = template.content.firstElementChild!.cloneNode(true) as HTMLElement;
  root.querySelector(".title")!.textContent = title;
  drawMeter(root, limit, period, current.showRemaining);
  if (current.showRemaining) root.querySelector(".ideal dt")!.textContent = "적정 남은 양";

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

function extraText(usage: Latest["usage"]): string {
  if (!usage?.extra) return "";
  const { used, monthlyLimit, currency } = usage.extra;
  const money = new Intl.NumberFormat("ko-KR", { style: "currency", currency });
  const limit = monthlyLimit === null ? "" : ` / ${money.format(monthlyLimit)}`;
  return `추가 사용량 ${money.format(used)}${limit}`;
}

function resetsText({ count, expiresAt }: { count: number; expiresAt: number | null }): string {
  if (count === 0) return "없음";
  if (expiresAt === null) return `${count}개`;
  return `${count}개 · ${when(expiresAt)}${count === 1 ? "까지" : "부터 만료"}`;
}

function renderService(
  service: Service,
  latest: Latest | null,
  spent: { fiveHour: string | null; sevenDay: string | null },
) {
  const root = element(service);
  root.hidden = latest === null;
  if (latest === null) return;
  const { usage } = latest;
  const showText = (name: string, text: string) => {
    const line = root.querySelector<HTMLElement>(`.${name}`)!;
    line.textContent = text;
    line.hidden = text === "";
  };
  root.classList.toggle("stale", latest.problem !== null);
  showText("plan", usage?.plan ?? "");
  showText("notice", noticeText(service, latest));

  const sections: HTMLElement[] = [];
  if (usage?.fiveHour) sections.push(limitSection("5시간", usage.fiveHour, FIVE_HOURS, spent.fiveHour));
  if (usage?.sevenDay) sections.push(limitSection("주간", usage.sevenDay, WEEK, spent.sevenDay));
  for (const { model, limit } of usage?.models ?? []) {
    sections.push(limitSection(`주간 · ${model}`, limit, WEEK, null));
  }
  const limits = root.querySelector<HTMLElement>(".limits")!;
  limits.replaceChildren(...sections);
  limits.hidden = sections.length === 0;
  showText("extra", extraText(usage));
}

/** 두 서비스를 받은 시각이 다르면 따로 적는다. */
function updatedText({ claude, chatgpt }: BarState): string {
  const at = (latest: Latest | null) => (latest?.updatedAt ? clock.format(latest.updatedAt) : "");
  const [first, second] = [at(claude), at(chatgpt)];
  if (first && second && first !== second) return `Claude ${first} · ChatGPT ${second} 갱신`;
  return first || second ? `${first || second} 갱신` : "";
}

function render(state: BarState) {
  current = state;
  if (state.claude.updatedAt !== costOf) {
    costOf = state.claude.updatedAt;
    void invoke<Cost>("cost").then((result) => {
      cost = result;
      // 계산하는 사이에 새 상태가 왔을 수 있다.
      render(current);
    });
  }
  const spent = { fiveHour: costText(cost?.fiveHour), sevenDay: costText(cost?.sevenDay) };
  renderService("claude", state.claude, spent);
  signIn.hidden = state.claude.problem !== "signIn";
  renderService("chatgpt", state.chatgpt, { fiveHour: null, sevenDay: null });
  const resets = state.chatgpt?.usage?.resets ?? null;
  element("resets").hidden = resets === null;
  element("resets").querySelector("dd")!.textContent = resets && resetsText(resets);
  element("updated").textContent = updatedText(state);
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
signIn.addEventListener("click", () => {
  // 브라우저가 앞으로 나오면 위젯은 저절로 닫힌다. 다시 열면 다시 누를 수 있다.
  signIn.disabled = true;
  signIn.textContent = "브라우저에서 계속해 주세요";
  invoke("sign_in").catch(() => {
    signIn.textContent = "Claude Code를 실행하지 못했습니다";
  });
});
addEventListener("keydown", (event) => {
  if (event.key === "Escape") void invoke("close_detail");
});
addEventListener("contextmenu", (event) => event.preventDefault());
addEventListener("resize", fitWindow);
void watchState(render);
