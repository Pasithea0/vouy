# Vouy (Português)

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · [中文](README.zh.md) · [العربية](README.ar.md) · [Português](README.pt.md) · [한국어](README.ko.md)

**Um workspace nativo e rápido para programar, navegar, planejar e entregar projetos com IA.**

Em vez de um Electron pesado, o Vouy compila um **motor de agentes em Zig 0.17** e uma **interface desktop em Rust GPUI** (Metal, Vulkan e DirectX 11) em um único binário nativo. Sem Electron, sem conta obrigatória e sem telemetria.

## Por que usar o Vouy

- **Rápido de verdade:** Renderização direta na GPU que continua fluida em sessões longas.
- **Tudo em um só app:** Navegador integrado, pré-visualização nativa de `.xlsx`, `.docx`, `.pptx` e `.pdf`, diffs do Git, tarefas e páginas (**My Attention**), automações agendadas (**Tides**) e time multiagente (**Crew**).
- **40+ modelos e uso local:** Anthropic, OpenAI, DeepSeek, Gemini, OpenRouter, xAI, Qwen, Ollama, LM Studio e Apple Intelligence.
- **Local-first:** Sessões, banco SQLite e chaves de API ficam no seu computador.

## Instalação rápida

```bash
# macOS e Linux
curl -fsSL https://agents.vo.uy/install | sh
```

```powershell
# Windows (PowerShell)
irm https://agents.vo.uy/install.ps1 | iex
```

## Contribuir

- [Abrir uma issue](https://github.com/mohameodo/vouy/issues/new)
- [Ver issues abertas](https://github.com/mohameodo/vouy/issues)
- [Pull requests](https://github.com/mohameodo/vouy/pulls)
- [Guia de contribuição](../../CONTRIBUTING.md)
