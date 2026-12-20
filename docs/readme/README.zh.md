# Vouy (中文)

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · [中文](README.zh.md) · [العربية](README.ar.md) · [Português](README.pt.md) · [한국어](README.ko.md)

**一个极速的原生工作空间，把 AI 编程、浏览器调试、规划和交付全部装进同一个应用。**

大多数 AI 编程工具都套着笨重的 Electron 外壳。Vouy 用 **Zig 0.17 核心引擎**和 **Rust GPUI 原生界面**（Metal、Vulkan、DirectX 11）编译成单个原生可执行文件。无需 Electron，无需强制登录，无遥测上报。

## 为什么选择 Vouy

- **真正的快：** GPU 直接渲染，长时间多步骤任务依然流畅响应。
- **一站式完成真实工作：** 内置浏览器、`.xlsx`/`.docx`/`.pptx`/`.pdf` 原生预览、Git Diff、任务与笔记（**My Attention**）、定时后台任务（**Tides**）和并行多智能体（**Crew**）。
- **40+ 云端与本地模型：** Anthropic、OpenAI、DeepSeek、Gemini、OpenRouter、xAI、Qwen、Ollama、LM Studio 以及本地 Apple Intelligence。
- **本地优先与隐私：** 会话记录、SQLite 工作区和 API 密钥全部保存在你的电脑上。

## 快速安装

```bash
# macOS & Linux
curl -fsSL https://agents.vo.uy/install | sh
```

```powershell
# Windows (PowerShell)
irm https://agents.vo.uy/install.ps1 | iex
```

## 参与贡献

- [提交 Issue](https://github.com/mohameodo/vouy/issues/new)
- [查看开放中的 Issues](https://github.com/mohameodo/vouy/issues)
- [Pull Requests](https://github.com/mohameodo/vouy/pulls)
- [贡献指南](../../CONTRIBUTING.md)
