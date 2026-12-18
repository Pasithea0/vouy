# Vouy Mobile Companion

Lightweight, zero-dependency mobile web app and Telegram Mini App for Vouy (`index.html`, `style.css`, `app.js`).

## Open Locally

Serve `dev/mobile` with any static HTTP server (or open `index.html` directly in a browser for standalone preview):

```sh
python3 -m http.server 8787 -d dev/mobile
```

Then open `http://localhost:8787` on desktop or mobile (using your LAN IP or a tunnel).

## Host as a Telegram Mini App

1. Host the `dev/mobile/` directory over HTTPS (e.g., Cloudflare Pages, Vercel, GitHub Pages, or behind a tunnel/reverse proxy).
2. In Telegram, open `@BotFather` and create or select your bot.
3. Run `/newapp` (or `/setmenubutton`) and set the Web App URL to your hosted `https://...` URL.
4. Open the bot in Telegram and launch the Mini App.

The Telegram WebApp SDK (`https://telegram.org/js/telegram-web-app.js`) loads with `defer` and falls back cleanly when offline or outside Telegram.

## Features

- **Natural chat UI**: Smooth message bubbles, auto-growing pill composer, light/dark `prefers-color-scheme` and Telegram theme sync.
- **`@project` mentions**: Type `@` to autocomplete and route messages to a project.
- **`/` commands**: Type `/` for `/projects`, `/use`, `/models`, `/model`, `/status`, and `/help` (with argument completion for `/use` and `/model`).
- **Server connection sheet**: Store an optional remote Vouy server URL and passkey/token in `localStorage` (`Authorization: Bearer <token>` and `X-Telegram-Init-Data` when inside Telegram), or use standalone local mode.
- **Settings sheet**: Switch active project, pick model, or clear chat history.
