/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  darkMode: "class",
  theme: {
    extend: {
      colors: {
        // ── Surface scale — true dark ────────────────────────────────────
        surface: {
          0: "#0c0c0e",   // app bg (deepest)
          1: "#111115",   // sidebar bg
          2: "#181820",   // card bg
          3: "#1e1e28",   // card hover / input
          4: "#262632",   // subtlest chip bg
        },
        border: "#28283a",
        "border-subtle": "#1c1c28",
        "border-focus": "#4c4af0",
        // ── Accent — deep violet ─────────────────────────────────────────
        accent: {
          DEFAULT: "#7c6af7",
          light:   "#a594fa",
          hover:   "#9281f9",
          muted:   "rgba(124,106,247,0.14)",
          glow:    "rgba(124,106,247,0.35)",
        },
        // ── Semantic status ──────────────────────────────────────────────
        syncing: {
          DEFAULT: "#22c55e",   // green dot
          muted:   "rgba(34,197,94,0.15)",
        },
        paused: {
          DEFAULT: "#f59e0b",   // amber dot
          muted:   "rgba(245,158,11,0.15)",
        },
        // ── IDE badge palette ────────────────────────────────────────────
        ide: {
          vscode:   "#3b82f6",
          cursor:   "#a855f7",
          claude:   "#f59e0b",
          windsurf: "#14b8a6",
          manual:   "#6b7280",
        },
      },
      fontFamily: {
        sans: ["Inter", "system-ui", "sans-serif"],
        mono: ["JetBrains Mono", "Fira Code", "ui-monospace", "monospace"],
      },
      fontSize: {
        "2xs": ["0.625rem", { lineHeight: "1rem" }],
      },
      boxShadow: {
        card:        "0 1px 3px rgba(0,0,0,.45), 0 1px 2px rgba(0,0,0,.35)",
        "card-hover":"0 4px 14px rgba(0,0,0,.55), 0 0 0 1px rgba(124,106,247,.12)",
        glow:        "0 0 20px rgba(124,106,247,.25)",
        inner:       "inset 0 1px 0 rgba(255,255,255,.04)",
      },
      animation: {
        "fade-in":  "fadeIn 120ms ease-out",
        "slide-in": "slideIn 140ms ease-out",
        "pulse-slow":"pulseSlow 2.4s ease-in-out infinite",
      },
      keyframes: {
        fadeIn:     { "0%": { opacity: "0" },                               "100%": { opacity: "1" } },
        slideIn:    { "0%": { opacity: "0", transform: "translateY(-4px)" }, "100%": { opacity: "1", transform: "translateY(0)" } },
        pulseSlow:  { "0%,100%": { opacity: "1" }, "50%": { opacity: "0.45" } },
      },
    },
  },
  plugins: [],
};
