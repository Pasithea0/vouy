# vouy-hermes

Vouy's backend, replaced. It does no agent work of its own: it connects to a Hermes Agent you already
run and drives it. Your agents are Hermes profiles, chats are Hermes sessions, memory is Hermes's,
and Telegram (or any other platform) is configured on Hermes so Hermes is the one who sends and
receives — with or without Vouy open.

    Vouy.app  --stdio ACP-->  vouy-hermes acp  --HTTP+WS-->  your Hermes

Nothing from Hermes is vendored or pinned here except its MIT-licensed typed client under
`vendor/`, so keeping up with Hermes means nothing more than connecting to a newer one.

## Point Vouy at it

```bash
VOUY_BIN="$PWD/hermes/bin/vouy-hermes" ./Vouy   # or set it in the launcher
```

The GUI spawns `$VOUY_BIN acp` and speaks ACP to it, exactly as it did to its own engine.

## Run it by hand

```bash
node src/main.ts connect http://127.0.0.1:9120   # probe, save, and say what it found
node src/main.ts agents                          # the Hermes profiles
node src/main.ts chats                           # recent sessions
node src/main.ts settings                        # local settings page
node --test                                      # the gate
```

A newer Node runs the TypeScript directly; `bun build src/main.ts --compile` produces one binary to
ship with the app.

## Design

`docs/BRIEFING.md` holds the contract every part of this folder follows: layers, file ownership,
auth modes, gateway methods and the rules for tests. Read it before changing anything here.
