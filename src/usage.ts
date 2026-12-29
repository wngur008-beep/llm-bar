/** 막대와 상세 위젯이 함께 쓰는 상태와 계산. */

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface Limit {
  usedPercent: number;
  /** 초기화 시각(epoch ms). */
  resetsAt: number | null;
}

/** 서비스 하나의 마지막 결과. */
export interface Latest {
  /** 마지막으로 조회에 성공한 값. */
  usage: {
    plan: string | null;
    fiveHour: Limit | null;
    sevenDay: Limit | null;
    models: { model: string; limit: Limit }[];
    extra: { used: number; monthlyLimit: number | null; currency: string } | null;
    /** 받아 둔 한도 초기화. 알 수 없으면 null(Claude는 늘 null). */
    resets: { count: number; expiresAt: number | null } | null;
  } | null;
  /** 마지막 조회가 실패한 이유. */
  problem: "signIn" | "failed" | null;
  /** `usage`를 받은 시각(epoch ms). */
  updatedAt: number | null;
}

export interface BarState {
  claude: Latest;
  /** 설정에서 껐으면 null. */
  chatgpt: Latest | null;
  lightTaskbar: boolean;
  /** 사용한 양 대신 남은 양을 보여 준다. */
  showRemaining: boolean;
}

export const MINUTE = 60_000;
export const FIVE_HOURS = 5 * 60 * MINUTE;
export const WEEK = 7 * 24 * 60 * MINUTE;

/** 남은 시간은 초기화 시각과 PC 시계만으로 계산한다. */
export function timeLeft(resetsAt: number): string {
  const minutes = Math.max(0, Math.ceil((resetsAt - Date.now()) / MINUTE));
  const hours = Math.floor(minutes / 60);
  if (hours >= 24) return `${Math.floor(hours / 24)}일`;
  if (hours === 0) return `${minutes}분`;
  return minutes % 60 === 0 ? `${hours}시간` : `${hours}시간 ${minutes % 60}분`;
}

/** 적정 사용량(%). 초기화될 때까지 고르게 나눠 쓴다면 지금쯤 썼을 양이다. */
export function pace(resetsAt: number, period: number): number {
  const elapsed = 1 - (resetsAt - Date.now()) / period;
  return Math.min(100, Math.max(0, elapsed * 100));
}

/** 퍼센트, 진행 막대, 적정 사용량 선을 그린다. 색은 언제나 사용한 양으로 정한다. */
export function drawMeter(
  root: HTMLElement,
  { usedPercent, resetsAt }: Limit,
  period: number,
  showRemaining: boolean,
) {
  // 색 기준은 화면에 보이는 숫자와 같은 값을 쓴다.
  const percent = Math.round(usedPercent);
  const left = Math.max(0, 100 - percent);
  root.dataset.level = percent >= 90 ? "high" : percent >= 70 ? "warn" : "normal";
  root.querySelector(".percent")!.textContent = showRemaining ? `${left}% 남음` : `${percent}%`;
  root.querySelector<HTMLElement>(".fill")!.style.width = `${showRemaining ? left : Math.min(percent, 100)}%`;

  const line = root.querySelector<HTMLElement>(".pace")!;
  line.hidden = resetsAt === null;
  if (resetsAt === null) return;
  const ideal = pace(resetsAt, period);
  line.style.left = `${showRemaining ? 100 - ideal : ideal}%`;
}

const SIGN_IN_HINT = {
  claude: "Claude Code를 한 번 실행해 주세요",
  chatgpt: "Codex에 ChatGPT로 로그인해 주세요",
};
/** 화면에서 그 서비스를 담는 요소의 id이기도 하다. */
export type Service = keyof typeof SIGN_IN_HINT;

/** 값 옆에 붙이는 안내. 보여 줄 값이 없으면 안내만 나온다. */
export function noticeText(service: Service, { usage, problem }: Latest): string {
  if (problem === null) return usage ? "" : "불러오는 중…";
  if (problem === "failed") return usage ? "오래된 값" : "사용량을 가져오지 못했습니다";
  const hint = SIGN_IN_HINT[service];
  return usage ? `오래된 값\n${hint}` : hint;
}

/** 상태가 바뀔 때마다, 그리고 시간이 흐르도록 10초마다 `render`를 부른다. */
export async function watchState(render: (state: BarState) => void) {
  let state: BarState | undefined;
  const draw = () => {
    if (!state) return;
    document.documentElement.dataset.theme = state.lightTaskbar ? "light" : "dark";
    render(state);
  };
  await listen<BarState>("bar-state", (event) => {
    state = event.payload;
    draw();
  });
  // 기다리는 사이에 이벤트가 먼저 왔으면 그쪽이 최신이다.
  const initial = await invoke<BarState>("bar_state");
  state ??= initial;
  draw();
  setInterval(draw, 10_000);
}
