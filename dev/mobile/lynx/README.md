# Vouy Mobile (Lynx JS)

Minimal Lynx React (`@lynx-js/react` + `@lynx-js/rspeedy`) cross-platform mobile companion for Vouy Desktop.

## Structure

- `package.json` — Lynx React + Rspeedy scripts (`dev`, `build`, `preview`)
- `lynx.config.ts` — Rspeedy config with `pluginReactLynx()` and `pluginQRCode()`
- `tsconfig.json` — TypeScript configuration for `@lynx-js/react`
- `src/index.tsx` — Lynx root entry point
- `src/App.tsx` — Home (animated sky wash + pill composer), Chats Drawer, Crew Chat, 2-column More Grid, and QR/Server Pairing
- `src/App.css` — Borderless, shadow-free, glow-free Vouy design tokens

## Run Locally

```sh
cd dev/mobile/lynx
npm install
npm run dev
```

Scan the dev QR code with Lynx Explorer to preview on iOS or Android.
