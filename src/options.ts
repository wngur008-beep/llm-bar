import { invoke } from "@tauri-apps/api/core";
import type { BarState } from "./usage";

interface Settings {
  intervalMinutes: number;
  showRemaining: boolean;
  chatgpt: boolean;
  autostart: boolean;
}

const element = (id: string) => document.getElementById(id)!;
const interval = element("interval") as HTMLInputElement;
const show = element("show") as HTMLSelectElement;
const chatgpt = element("chatgpt") as HTMLInputElement;
const autostart = element("autostart") as HTMLInputElement;

function showMinutes() {
  element("minutes").textContent = `${interval.value}분`;
}

function render(settings: Settings) {
  interval.value = String(settings.intervalMinutes);
  show.value = settings.showRemaining ? "remaining" : "used";
  chatgpt.checked = settings.chatgpt;
  autostart.checked = settings.autostart;
  showMinutes();
}

interval.addEventListener("input", showMinutes);
element("options").addEventListener("change", async () => {
  render(
    await invoke<Settings>("save_settings", {
      intervalMinutes: interval.valueAsNumber,
      showRemaining: show.value === "remaining",
      chatgpt: chatgpt.checked,
      autostart: autostart.checked,
    }),
  );
});
addEventListener("contextmenu", (event) => event.preventDefault());

const { lightTaskbar } = await invoke<BarState>("bar_state");
document.documentElement.dataset.theme = lightTaskbar ? "light" : "dark";
render(await invoke<Settings>("settings"));
