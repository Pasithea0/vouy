# Vouy (Español)

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · [中文](README.zh.md) · [العربية](README.ar.md) · [Português](README.pt.md) · [한국어](README.ko.md)

**Un espacio de trabajo nativo y ultrarrápido para programar, navegar, planificar y lanzar proyectos con IA.**

La mayoría de las herramientas de IA envuelven un navegador pesado en Electron. Vouy compila un **motor de agentes en Zig 0.17** y una **interfaz de escritorio en Rust GPUI** (Metal, Vulkan y DirectX 11) en un solo binario nativo. Sin Electron, sin Node obligatorio, sin cuenta forzada y sin telemetría.

## Por qué usar Vouy

- **Rápido de verdad:** Inicio instantáneo y renderizado por GPU que sigue fluido en sesiones largas.
- **Todo en un solo lugar:** Navegador integrado con inspector DOM, vistas previas nativas de `.xlsx`, `.docx`, `.pptx` y `.pdf`, diffs de Git, tareas y páginas (**My Attention**), automatizaciones programadas (**Tides**) y equipo multiagente (**Crew**).
- **Más de 40 modelos y ejecución local:** Anthropic, OpenAI, DeepSeek, Gemini, OpenRouter, xAI, Qwen, Mistral, Groq, Copilot, Ollama, LM Studio y Apple Intelligence en el dispositivo.
- **Control total:** Automatización de escritorio (macOS, Windows, Linux), iOS Simulator, voz **Glide** y servidor remoto cifrado (`X25519` + `AES-256-GCM`).

## Instalación rápida

```bash
# macOS y Linux
curl -fsSL https://agents.vo.uy/install | sh
```

```powershell
# Windows (PowerShell)
irm https://agents.vo.uy/install.ps1 | iex
```

## Contribuir

- [Abrir un issue](https://github.com/mohameodo/vouy/issues/new)
- [Ver issues abiertos](https://github.com/mohameodo/vouy/issues)
- [Pull requests](https://github.com/mohameodo/vouy/pulls)
- [Guía de contribución](../../CONTRIBUTING.md)
