import { defineConfig } from "vite";

export default defineConfig({
  // Rust 컴파일 오류가 화면에서 지워지지 않게 한다.
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: {
    target: "es2022",
    rollupOptions: { input: ["bar.html", "detail.html", "options.html"] },
  },
});
