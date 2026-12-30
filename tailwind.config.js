/** @type {import('tailwindcss').Config} */
export default {
  darkMode: "class",
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  theme: {
    extend: {
      colors: {
        surface: {
          DEFAULT: "#ffffff",
          dark: "#0f1115",
        },
        card: {
          DEFAULT: "#f4f5f7",
          dark: "#181b22",
        },
        edge: {
          DEFAULT: "#e4e6eb",
          dark: "#262a35",
        },
        accent: {
          DEFAULT: "#3b82f6",
          soft: "#60a5fa",
        },
        ok: "#22c55e",
        warn: "#f59e0b",
        bad: "#ef4444",
      },
      fontFamily: {
        sans: [
          "Segoe UI",
          "system-ui",
          "-apple-system",
          "Roboto",
          "sans-serif",
        ],
        mono: ["Cascadia Mono", "Consolas", "monospace"],
      },
      boxShadow: {
        glow: "0 0 40px 4px rgba(59,130,246,0.35)",
        "glow-ok": "0 0 40px 4px rgba(34,197,94,0.30)",
        "glow-warn": "0 0 40px 4px rgba(245,158,11,0.30)",
        "glow-bad": "0 0 40px 4px rgba(239,68,68,0.30)",
      },
    },
  },
  plugins: [],
};
