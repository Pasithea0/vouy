# Vouy (日本語)

[English](../../README.md) · [Español](README.es.md) · [Français](README.fr.md) · [Deutsch](README.de.md) · [日本語](README.ja.md) · [中文](README.zh.md) · [العربية](README.ar.md) · [Português](README.pt.md) · [한국어](README.ko.md)

**AI による開発・ブラウジング・計画・出荷をひとつにまとめた高速ネイティブワークスペース。**

重い Electron アプリではなく、Vouy は **Zig 0.17 のコアエンジン**と **Rust GPUI のデスクトップ UI** (Metal / Vulkan / DirectX 11) を 1 つのネイティブバイナリにコンパイルします。アカウント強制なし、テレメトリなし。

## Vouy が選ばれる理由

- **圧倒的な速さ:** GPU 直接描画で長時間のエージェント実行でも軽快に動作します。
- **必要なものをすべて内蔵:** 内蔵ブラウザ、`.xlsx` / `.docx` / `.pptx` / `.pdf` ネイティブプレビュー、Git 差分、タスク管理 (**My Attention**)、自動実行 (**Tides**)、並列チーム (**Crew**)。
- **40 以上のモデルとローカル実行:** Anthropic、OpenAI、DeepSeek、Gemini、OpenRouter、xAI、Qwen、Ollama、LM Studio、Apple Intelligence に対応。
- **ローカルファースト:** セッション、データベース、API キーはすべて自分の端末に保存されます。

## クイックインストール

```bash
# macOS & Linux
curl -fsSL https://agents.vo.uy/install | sh
```

```powershell
# Windows (PowerShell)
irm https://agents.vo.uy/install.ps1 | iex
```

## コントリビューション

- [Issue を作成](https://github.com/mohameodo/vouy/issues/new)
- [オープンな Issue 一覧](https://github.com/mohameodo/vouy/issues)
- [Pull Requests](https://github.com/mohameodo/vouy/pulls)
- [貢献ガイド](../../CONTRIBUTING.md)
