(() => {
  "use strict";

  const STORAGE_KEY = "vouy.mobile.v1";

  const COMMANDS = [
    { name: "/projects", usage: "/projects", desc: "List available projects", takesArg: false },
    { name: "/use", usage: "/use <project>", desc: "Switch active project", takesArg: true },
    { name: "/models", usage: "/models", desc: "List available models", takesArg: false },
    { name: "/model", usage: "/model <name>", desc: "Switch active model", takesArg: true },
    { name: "/status", usage: "/status", desc: "Show current session & server status", takesArg: false },
    { name: "/help", usage: "/help", desc: "Show commands and @mention tips", takesArg: false },
  ];

  const DEFAULT_PROJECTS = [
    { id: "vouy", name: "vouy", hint: "Main workspace" },
    { id: "app", name: "app", hint: "Desktop UI & shell" },
    { id: "engine", name: "engine", hint: "Core runtime & gateway" },
    { id: "mobile", name: "mobile", hint: "Companion & Mini App" },
  ];

  const DEFAULT_MODELS = [
    { id: "auto", name: "Auto", hint: "Recommended routing" },
    { id: "claude-sonnet", name: "Claude Sonnet", hint: "Balanced speed & reasoning" },
    { id: "gpt-5", name: "GPT-5", hint: "Deep coding & planning" },
    { id: "gemini-pro", name: "Gemini Pro", hint: "Fast multimodal context" },
  ];

  const state = {
    phase: "idle", // idle | composing | autocomplete | sending | sheet
    activeSheet: null, // null | "connection" | "settings"
    serverUrl: "",
    token: "",
    connected: false,
    tgMode: false,
    tgUser: null,
    projects: [...DEFAULT_PROJECTS],
    models: [...DEFAULT_MODELS],
    activeProject: "vouy",
    activeModel: "auto",
    messages: [],
    autocomplete: {
      open: false,
      mode: null, // "mention" | "command" | "use_arg" | "model_arg"
      start: 0,
      end: 0,
      items: [],
      selectedIndex: 0,
    },
  };

  const dom = {};

  function $(id) {
    return document.getElementById(id);
  }

  function cacheDom() {
    dom.app = $("app");
    dom.brandBtn = $("brandBtn");
    dom.projectChip = $("projectChip");
    dom.projectChipLabel = $("projectChipLabel");
    dom.connectBtn = $("connectBtn");
    dom.settingsBtn = $("settingsBtn");
    dom.chatScroll = $("chatScroll");
    dom.emptyState = $("emptyState");
    dom.quickPills = $("quickPills");
    dom.messageList = $("messageList");
    dom.popover = $("autocompletePopover");
    dom.composerForm = $("composerForm");
    dom.composerInput = $("composerInput");
    dom.sendBtn = $("sendBtn");
    dom.sheetBackdrop = $("sheetBackdrop");
    dom.connectionSheet = $("connectionSheet");
    dom.connectionForm = $("connectionForm");
    dom.connectionSubtitle = $("connectionSubtitle");
    dom.serverUrlInput = $("serverUrlInput");
    dom.serverTokenInput = $("serverTokenInput");
    dom.connectionNotice = $("connectionNotice");
    dom.disconnectBtn = $("disconnectBtn");
    dom.settingsSheet = $("settingsSheet");
    dom.projectPicker = $("projectPicker");
    dom.modelPicker = $("modelPicker");
    dom.openConnectFromSettingsBtn = $("openConnectFromSettingsBtn");
    dom.clearChatBtn = $("clearChatBtn");
  }

  function loadPersistedState() {
    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      if (!raw) return;
      const saved = JSON.parse(raw);
      if (typeof saved.serverUrl === "string") state.serverUrl = saved.serverUrl;
      if (typeof saved.token === "string") state.token = saved.token;
      if (typeof saved.activeProject === "string") state.activeProject = saved.activeProject;
      if (typeof saved.activeModel === "string") state.activeModel = saved.activeModel;
      if (Array.isArray(saved.messages)) state.messages = saved.messages.slice(-80);
    } catch (_) {
      // Ignore malformed storage
    }
  }

  function persistState() {
    try {
      localStorage.setItem(
        STORAGE_KEY,
        JSON.stringify({
          serverUrl: state.serverUrl,
          token: state.token,
          activeProject: state.activeProject,
          activeModel: state.activeModel,
          messages: state.messages.slice(-80),
        })
      );
    } catch (_) {
      // Ignore storage quota errors
    }
  }

  function initTelegram() {
    const tg = window.Telegram && window.Telegram.WebApp;
    if (!tg) return;

    state.tgMode = true;
    state.tgUser = tg.initDataUnsafe && tg.initDataUnsafe.user ? tg.initDataUnsafe.user : null;

    try {
      tg.ready();
      tg.expand();
      applyTelegramTheme(tg);
      tg.onEvent("themeChanged", () => applyTelegramTheme(tg));
    } catch (_) {
      // Safe fallback outside full Telegram client
    }
  }

  function applyTelegramTheme(tg) {
    if (!tg) return;
    const scheme = tg.colorScheme === "dark" ? "dark" : tg.colorScheme === "light" ? "light" : null;
    if (scheme) {
      document.documentElement.setAttribute("data-theme", scheme);
      const bg = scheme === "dark" ? "#0a0a0a" : "#ffffff";
      try {
        tg.setHeaderColor(bg);
        tg.setBackgroundColor(bg);
      } catch (_) {}
    }
  }

  function haptic(type = "light") {
    try {
      const tg = window.Telegram && window.Telegram.WebApp;
      tg && tg.HapticFeedback && tg.HapticFeedback.impactOccurred(type);
    } catch (_) {}
  }

  function transition(nextPhase) {
    if (state.activeSheet) {
      state.phase = "sheet";
    } else if (nextPhase) {
      state.phase = nextPhase;
    } else if (state.autocomplete.open) {
      state.phase = "autocomplete";
    } else if (dom.composerInput && dom.composerInput.value.trim().length > 0) {
      state.phase = "composing";
    } else {
      state.phase = "idle";
    }
    dom.app.setAttribute("data-state", state.phase);
  }

  function escapeHtml(str) {
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function formatInline(text) {
    let html = escapeHtml(text);
    html = html.replace(/`([^`\n]+)`/g, "<code>$1</code>");
    html = html.replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>");
    html = html.replace(/(^|\s)(@[a-zA-Z0-9_-]+)/g, '$1<span class="mention-tag">$2</span>');
    return html;
  }

  function renderRichText(text) {
    const raw = String(text || "");
    const parts = raw.split(/```([\s\S]*?)```/g);
    let out = "";

    for (let i = 0; i < parts.length; i++) {
      if (i % 2 === 1) {
        const code = parts[i].replace(/^[a-zA-Z0-9_-]+\n/, "").replace(/\n$/, "");
        out += `<pre><code>${escapeHtml(code)}</code></pre>`;
      } else {
        const paragraphs = parts[i]
          .trim()
          .split(/\n{2,}/)
          .filter(Boolean);
        for (const para of paragraphs) {
          const lines = para.split("\n").map(formatInline).join("<br>");
          out += `<p>${lines}</p>`;
        }
      }
    }

    return out || `<p>${escapeHtml(raw)}</p>`;
  }

  function renderHeader() {
    dom.projectChipLabel.textContent = `@${state.activeProject}`;
  }

  function renderMessages() {
    const hasMessages = state.messages.length > 0;
    dom.emptyState.hidden = hasMessages;
    dom.messageList.innerHTML = "";

    for (const msg of state.messages) {
      const article = document.createElement("article");
      article.className = `msg msg-${msg.role}${msg.error ? " msg-error" : ""}`;

      if (msg.meta) {
        const meta = document.createElement("div");
        meta.className = "msg-meta";
        meta.textContent = msg.meta;
        article.appendChild(meta);
      }

      const bubble = document.createElement("div");
      bubble.className = "bubble";

      if (msg.pending) {
        bubble.innerHTML = `<span class="thinking-text">${escapeHtml(msg.text || "Thinking…")}</span>`;
      } else {
        bubble.innerHTML = renderRichText(msg.text);
      }

      article.appendChild(bubble);
      dom.messageList.appendChild(article);
    }

    scrollToBottom();
  }

  function scrollToBottom() {
    requestAnimationFrame(() => {
      dom.chatScroll.scrollTop = dom.chatScroll.scrollHeight;
    });
  }

  function appendMessage(msg) {
    const entry = {
      id: msg.id || `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      role: msg.role,
      text: msg.text,
      meta: msg.meta || "",
      pending: Boolean(msg.pending),
      error: Boolean(msg.error),
    };
    state.messages.push(entry);
    if (!entry.pending) persistState();
    renderMessages();
    return entry.id;
  }

  function updateMessage(id, patch) {
    const target = state.messages.find((m) => m.id === id);
    if (!target) return;
    Object.assign(target, patch);
    if (!target.pending) persistState();
    renderMessages();
  }

  function resizeComposer() {
    const el = dom.composerInput;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 132)}px`;
    dom.sendBtn.disabled = state.phase === "sending" || el.value.trim().length === 0;
  }

  /* Autocomplete state machine */
  function computeAutocomplete() {
    const input = dom.composerInput;
    const val = input.value;
    const cursor = typeof input.selectionStart === "number" ? input.selectionStart : val.length;
    const before = val.slice(0, cursor);

    // 1. `/use <query>` or `/model <query>` argument completion
    const argMatch = before.match(/^\/(use|model)\s+([^\s]*)$/);
    if (argMatch) {
      const cmd = argMatch[1];
      const query = argMatch[2].toLowerCase();
      if (cmd === "use") {
        const items = state.projects
          .filter((p) => p.id.toLowerCase().includes(query) || p.name.toLowerCase().includes(query))
          .map((p) => ({
            label: p.name,
            desc: p.hint || "Project",
            value: `/use ${p.id}`,
            execute: true,
          }));
        return openAutocomplete("use_arg", 0, cursor, items);
      }
      const items = state.models
        .filter((m) => m.id.toLowerCase().includes(query) || m.name.toLowerCase().includes(query))
        .map((m) => ({
          label: m.name,
          desc: m.id,
          value: `/model ${m.id}`,
          execute: true,
        }));
      return openAutocomplete("model_arg", 0, cursor, items);
    }

    // 2. `/` command completion at start of message
    const cmdMatch = before.match(/^\/([a-zA-Z0-9_-]*)$/);
    if (cmdMatch) {
      const query = `/${cmdMatch[1].toLowerCase()}`;
      const items = COMMANDS.filter((c) => c.name.startsWith(query)).map((c) => ({
        label: c.usage,
        desc: c.desc,
        value: c.takesArg ? `${c.name} ` : c.name,
        execute: !c.takesArg,
      }));
      return openAutocomplete("command", 0, cursor, items);
    }

    // 3. `@project` mention completion anywhere after start or whitespace
    const mentionMatch = before.match(/(^|\s)@([a-zA-Z0-9_-]*)$/);
    if (mentionMatch) {
      const prefix = mentionMatch[1];
      const query = mentionMatch[2].toLowerCase();
      const start = cursor - mentionMatch[0].length + prefix.length;
      const items = state.projects
        .filter((p) => p.id.toLowerCase().includes(query) || p.name.toLowerCase().includes(query))
        .map((p) => ({
          label: `@${p.id}`,
          desc: p.hint || p.name,
          value: `@${p.id} `,
          projectId: p.id,
          execute: false,
        }));
      return openAutocomplete("mention", start, cursor, items);
    }

    closeAutocomplete();
  }

  function openAutocomplete(mode, start, end, items) {
    if (!items.length) {
      closeAutocomplete();
      return;
    }
    state.autocomplete = {
      open: true,
      mode,
      start,
      end,
      items,
      selectedIndex: 0,
    };
    renderAutocomplete();
    transition("autocomplete");
  }

  function closeAutocomplete() {
    if (!state.autocomplete.open) return;
    state.autocomplete.open = false;
    state.autocomplete.items = [];
    dom.popover.hidden = true;
    dom.popover.innerHTML = "";
    transition();
  }

  function renderAutocomplete() {
    const { open, items, selectedIndex } = state.autocomplete;
    if (!open || !items.length) {
      dom.popover.hidden = true;
      return;
    }

    dom.popover.innerHTML = "";
    items.forEach((item, index) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `popover-item${index === selectedIndex ? " is-active" : ""}`;
      btn.setAttribute("role", "option");
      btn.setAttribute("aria-selected", index === selectedIndex ? "true" : "false");

      const main = document.createElement("span");
      main.className = "popover-main";
      main.textContent = item.label;

      const desc = document.createElement("span");
      desc.className = "popover-desc";
      desc.textContent = item.desc;

      btn.appendChild(main);
      btn.appendChild(desc);

      btn.addEventListener("mousedown", (e) => {
        e.preventDefault();
        applyAutocompleteItem(index);
      });
      btn.addEventListener("click", (e) => {
        e.preventDefault();
        applyAutocompleteItem(index);
      });

      dom.popover.appendChild(btn);
    });

    dom.popover.hidden = false;
  }

  function applyAutocompleteItem(index) {
    const item = state.autocomplete.items[index];
    if (!item) return;

    haptic("light");
    const { start, end } = state.autocomplete;
    const current = dom.composerInput.value;
    const nextValue = current.slice(0, start) + item.value + current.slice(end);
    dom.composerInput.value = nextValue;

    const caret = start + item.value.length;
    dom.composerInput.setSelectionRange(caret, caret);
    resizeComposer();

    if (item.execute) {
      closeAutocomplete();
      handleSubmit();
      return;
    }

    closeAutocomplete();
    computeAutocomplete();
    dom.composerInput.focus();
  }

  /* Commands & Server communication */
  function buildHeaders() {
    const headers = { "Content-Type": "application/json" };
    if (state.token) {
      headers["Authorization"] = `Bearer ${state.token}`;
    }
    const tg = window.Telegram && window.Telegram.WebApp;
    if (tg && tg.initData) {
      headers["X-Telegram-Init-Data"] = tg.initData;
    }
    return headers;
  }

  function normalizedBaseUrl() {
    return state.serverUrl.trim().replace(/\/+$/, "");
  }

  async function fetchServerJson(path, options = {}, timeoutMs = 15000) {
    const base = normalizedBaseUrl();
    if (!base) throw new Error("No server URL configured");

    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    try {
      const res = await fetch(`${base}${path}`, {
        ...options,
        headers: { ...buildHeaders(), ...(options.headers || {}) },
        signal: controller.signal,
      });
      const text = await res.text();
      let data = null;
      try {
        data = text ? JSON.parse(text) : {};
      } catch (_) {
        data = { reply: text };
      }
      if (!res.ok) {
        throw new Error((data && (data.error || data.message)) || `HTTP ${res.status}`);
      }
      return data;
    } finally {
      clearTimeout(timer);
    }
  }

  async function syncServerMetadata() {
    const base = normalizedBaseUrl();
    if (!base) {
      state.connected = false;
      return { ok: false, reason: "local" };
    }

    try {
      const [statusRes, projectsRes, modelsRes] = await Promise.allSettled([
        fetchServerJson("/api/status", { method: "GET" }, 6000),
        fetchServerJson("/api/projects", { method: "GET" }, 6000),
        fetchServerJson("/api/models", { method: "GET" }, 6000),
      ]);

      const anySuccess =
        statusRes.status === "fulfilled" ||
        projectsRes.status === "fulfilled" ||
        modelsRes.status === "fulfilled";

      if (!anySuccess) {
        const err = statusRes.reason || projectsRes.reason || modelsRes.reason;
        state.connected = false;
        return { ok: false, reason: err ? err.message : "Unreachable" };
      }

      if (projectsRes.status === "fulfilled" && Array.isArray(projectsRes.value.projects)) {
        state.projects = projectsRes.value.projects.map((p) =>
          typeof p === "string" ? { id: p, name: p, hint: "Remote project" } : p
        );
      }

      if (modelsRes.status === "fulfilled" && Array.isArray(modelsRes.value.models)) {
        state.models = modelsRes.value.models.map((m) =>
          typeof m === "string" ? { id: m, name: m, hint: "Remote model" } : m
        );
      }

      if (statusRes.status === "fulfilled" && statusRes.value) {
        if (statusRes.value.activeProject) state.activeProject = statusRes.value.activeProject;
        if (statusRes.value.activeModel) state.activeModel = statusRes.value.activeModel;
      }

      state.connected = true;
      persistState();
      renderHeader();
      renderSettingsLists();
      return { ok: true };
    } catch (err) {
      state.connected = false;
      return { ok: false, reason: err.message };
    }
  }

  function findProject(query) {
    const q = query.trim().replace(/^@/, "").toLowerCase();
    return state.projects.find(
      (p) => p.id.toLowerCase() === q || p.name.toLowerCase() === q
    );
  }

  function findModel(query) {
    const q = query.trim().toLowerCase();
    return state.models.find(
      (m) => m.id.toLowerCase() === q || m.name.toLowerCase() === q
    );
  }

  async function runSlashCommand(raw) {
    const trimmed = raw.trim();
    const spaceIdx = trimmed.indexOf(" ");
    const cmd = (spaceIdx === -1 ? trimmed : trimmed.slice(0, spaceIdx)).toLowerCase();
    const arg = spaceIdx === -1 ? "" : trimmed.slice(spaceIdx + 1).trim();

    switch (cmd) {
      case "/projects": {
        const lines = state.projects.map((p) => {
          const mark = p.id === state.activeProject ? " **(active)**" : "";
          return `\`@${p.id}\` — ${p.hint || p.name}${mark}`;
        });
        appendMessage({
          role: "system",
          meta: "Projects",
          text: lines.join("\n\n"),
        });
        return true;
      }

      case "/use": {
        if (!arg) {
          appendMessage({
            role: "system",
            meta: "Usage",
            text: `Pass a project name, e.g. \`/use ${state.projects[0]?.id || "vouy"}\`.\n\nAvailable: ${state.projects.map((p) => `\`${p.id}\``).join(", ")}`,
          });
          return true;
        }
        const match = findProject(arg);
        if (!match) {
          appendMessage({
            role: "system",
            error: true,
            text: `Unknown project \`${arg}\`. Run \`/projects\` to see available projects.`,
          });
          return true;
        }
        state.activeProject = match.id;
        persistState();
        renderHeader();
        renderSettingsLists();
        appendMessage({
          role: "system",
          text: `Switched project to \`@${match.id}\`.`,
        });
        return true;
      }

      case "/models": {
        const lines = state.models.map((m) => {
          const mark = m.id === state.activeModel ? " **(active)**" : "";
          return `\`${m.id}\` — ${m.name}${m.hint ? ` (${m.hint})` : ""}${mark}`;
        });
        appendMessage({
          role: "system",
          meta: "Models",
          text: lines.join("\n\n"),
        });
        return true;
      }

      case "/model": {
        if (!arg) {
          appendMessage({
            role: "system",
            meta: "Usage",
            text: `Pass a model id, e.g. \`/model ${state.models[0]?.id || "auto"}\`.\n\nAvailable: ${state.models.map((m) => `\`${m.id}\``).join(", ")}`,
          });
          return true;
        }
        const match = findModel(arg);
        if (!match) {
          appendMessage({
            role: "system",
            error: true,
            text: `Unknown model \`${arg}\`. Run \`/models\` to see available models.`,
          });
          return true;
        }
        state.activeModel = match.id;
        persistState();
        renderSettingsLists();
        appendMessage({
          role: "system",
          text: `Switched model to \`${match.name}\`.`,
        });
        return true;
      }

      case "/status": {
        const modeLabel = state.serverUrl
          ? state.connected
            ? `Remote (${normalizedBaseUrl()})`
            : `Remote configured (${normalizedBaseUrl()})`
          : state.tgMode
          ? "Telegram Mini App (local mode)"
          : "Local preview mode";
        const userLine = state.tgUser
          ? `\nTelegram: **${state.tgUser.first_name || "User"}**${state.tgUser.username ? ` (@${state.tgUser.username})` : ""}`
          : "";
        appendMessage({
          role: "system",
          meta: "Status",
          text: `Mode: **${modeLabel}**\nProject: \`@${state.activeProject}\`\nModel: \`${state.activeModel}\`\nMessages: **${state.messages.length}**${userLine}`,
        });
        return true;
      }

      case "/help": {
        const list = COMMANDS.map((c) => `\`${c.usage}\` — ${c.desc}`).join("\n\n");
        appendMessage({
          role: "system",
          meta: "Commands & Mentions",
          text: `Type \`@project\` anywhere in a message to target a workspace.\n\n${list}`,
        });
        return true;
      }

      default:
        return false;
    }
  }

  function extractTargetProject(text) {
    const match = text.match(/(?:^|\s)@([a-zA-Z0-9_-]+)/);
    if (!match) return state.activeProject;
    const found = findProject(match[1]);
    return found ? found.id : state.activeProject;
  }

  async function sendPromptToBackend(text, targetProject) {
    const base = normalizedBaseUrl();
    if (base) {
      const payload = {
        message: text,
        project: targetProject,
        model: state.activeModel,
        history: state.messages
          .filter((m) => !m.pending && (m.role === "user" || m.role === "assistant"))
          .slice(-12)
          .map((m) => ({ role: m.role, content: m.text })),
      };
      const data = await fetchServerJson("/api/chat", {
        method: "POST",
        body: JSON.stringify(payload),
      }, 45000);
      state.connected = true;
      return data.reply || data.message || data.text || JSON.stringify(data);
    }

    // Standalone / Telegram Mini App local fallback
    await new Promise((r) => setTimeout(r, 420));
    const modelObj = findModel(state.activeModel);
    const modelName = modelObj ? modelObj.name : state.activeModel;
    return [
      `Received for \`@${targetProject}\` using **${modelName}**.`,
      `No remote Vouy server URL is set yet, so this message stayed local. Open the connection sheet in the top bar to link a remote endpoint.`,
    ].join("\n\n");
  }

  async function handleSubmit() {
    if (state.phase === "sending") return;
    const raw = dom.composerInput.value.trim();
    if (!raw) return;

    closeAutocomplete();
    dom.composerInput.value = "";
    resizeComposer();
    haptic("light");

    if (raw.startsWith("/")) {
      const handled = await runSlashCommand(raw);
      if (handled) {
        transition("idle");
        return;
      }
    }

    const targetProject = extractTargetProject(raw);
    if (targetProject !== state.activeProject) {
      state.activeProject = targetProject;
      persistState();
      renderHeader();
      renderSettingsLists();
    }

    appendMessage({ role: "user", text: raw });
    const pendingId = appendMessage({
      role: "assistant",
      meta: `@${targetProject} · ${state.activeModel}`,
      text: "Thinking…",
      pending: true,
    });

    transition("sending");
    resizeComposer();

    try {
      const reply = await sendPromptToBackend(raw, targetProject);
      updateMessage(pendingId, { text: reply, pending: false });
    } catch (err) {
      updateMessage(pendingId, {
        text: `Could not reach Vouy server: ${err.message}`,
        pending: false,
        error: true,
      });
    } finally {
      transition("idle");
      resizeComposer();
    }
  }

  /* Bottom sheets */
  function openSheet(name) {
    closeAutocomplete();
    state.activeSheet = name;
    dom.sheetBackdrop.hidden = false;
    dom.connectionSheet.hidden = name !== "connection";
    dom.settingsSheet.hidden = name !== "settings";

    if (name === "connection") {
      dom.serverUrlInput.value = state.serverUrl;
      dom.serverTokenInput.value = state.token;
      dom.connectionNotice.hidden = true;
      dom.connectionSubtitle.textContent = state.tgMode
        ? "Telegram Mini App · optional remote endpoint"
        : "Optional remote endpoint for Vouy";
    } else if (name === "settings") {
      renderSettingsLists();
    }

    transition("sheet");
    haptic("light");
  }

  function closeSheets() {
    if (!state.activeSheet) return;
    state.activeSheet = null;
    dom.sheetBackdrop.hidden = true;
    dom.connectionSheet.hidden = true;
    dom.settingsSheet.hidden = true;
    transition();
  }

  function renderSettingsLists() {
    dom.projectPicker.innerHTML = "";
    for (const proj of state.projects) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `option-row${proj.id === state.activeProject ? " is-selected" : ""}`;
      btn.setAttribute("role", "radio");
      btn.setAttribute("aria-checked", proj.id === state.activeProject ? "true" : "false");
      btn.innerHTML = `
        <span class="option-row-text">
          <span class="option-name">@${escapeHtml(proj.name)}</span>
          <span class="option-hint">${escapeHtml(proj.hint || "Project")}</span>
        </span>
        <span class="option-check">✓</span>
      `;
      btn.addEventListener("click", () => {
        state.activeProject = proj.id;
        persistState();
        renderHeader();
        renderSettingsLists();
        haptic("light");
      });
      dom.projectPicker.appendChild(btn);
    }

    dom.modelPicker.innerHTML = "";
    for (const model of state.models) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `option-row${model.id === state.activeModel ? " is-selected" : ""}`;
      btn.setAttribute("role", "radio");
      btn.setAttribute("aria-checked", model.id === state.activeModel ? "true" : "false");
      btn.innerHTML = `
        <span class="option-row-text">
          <span class="option-name">${escapeHtml(model.name)}</span>
          <span class="option-hint">${escapeHtml(model.hint || model.id)}</span>
        </span>
        <span class="option-check">✓</span>
      `;
      btn.addEventListener("click", () => {
        state.activeModel = model.id;
        persistState();
        renderSettingsLists();
        haptic("light");
      });
      dom.modelPicker.appendChild(btn);
    }
  }

  async function handleSaveConnection(e) {
    e.preventDefault();
    const url = dom.serverUrlInput.value.trim();
    const token = dom.serverTokenInput.value.trim();

    state.serverUrl = url;
    state.token = token;
    persistState();

    if (!url) {
      state.connected = false;
      dom.connectionNotice.textContent = "Saved local mode (no remote server URL).";
      dom.connectionNotice.hidden = false;
      return;
    }

    dom.connectionNotice.textContent = "Connecting…";
    dom.connectionNotice.hidden = false;

    const result = await syncServerMetadata();
    if (result.ok) {
      dom.connectionNotice.textContent = "Connected and saved.";
      setTimeout(() => closeSheets(), 450);
    } else {
      dom.connectionNotice.textContent = `Saved locally, but server check returned: ${result.reason}`;
    }
  }

  function handleDisconnect() {
    state.serverUrl = "";
    state.token = "";
    state.connected = false;
    state.projects = [...DEFAULT_PROJECTS];
    state.models = [...DEFAULT_MODELS];
    dom.serverUrlInput.value = "";
    dom.serverTokenInput.value = "";
    persistState();
    renderSettingsLists();
    dom.connectionNotice.textContent = "Switched to local mode.";
    dom.connectionNotice.hidden = false;
  }

  function handleClearChat() {
    state.messages = [];
    persistState();
    renderMessages();
    closeSheets();
    haptic("medium");
  }

  /* Event wiring */
  function bindEvents() {
    dom.brandBtn.addEventListener("click", () => {
      scrollToBottom();
    });

    dom.projectChip.addEventListener("click", () => openSheet("settings"));
    dom.connectBtn.addEventListener("click", () => openSheet("connection"));
    dom.settingsBtn.addEventListener("click", () => openSheet("settings"));
    dom.openConnectFromSettingsBtn.addEventListener("click", () => openSheet("connection"));

    dom.sheetBackdrop.addEventListener("click", closeSheets);
    document.querySelectorAll("[data-close-sheet]").forEach((btn) => {
      btn.addEventListener("click", closeSheets);
    });

    dom.connectionForm.addEventListener("submit", handleSaveConnection);
    dom.disconnectBtn.addEventListener("click", handleDisconnect);
    dom.clearChatBtn.addEventListener("click", handleClearChat);

    dom.quickPills.addEventListener("click", (e) => {
      const btn = e.target.closest("button");
      if (!btn) return;
      const insert = btn.getAttribute("data-insert");
      const run = btn.getAttribute("data-run");
      if (insert) {
        dom.composerInput.value = insert;
        dom.composerInput.focus();
        resizeComposer();
        computeAutocomplete();
      } else if (run) {
        dom.composerInput.value = run;
        handleSubmit();
      }
    });

    dom.composerInput.addEventListener("input", () => {
      resizeComposer();
      computeAutocomplete();
      transition();
    });

    dom.composerInput.addEventListener("click", () => {
      computeAutocomplete();
    });

    dom.composerInput.addEventListener("keydown", (e) => {
      if (state.autocomplete.open) {
        const len = state.autocomplete.items.length;
        if (e.key === "ArrowDown") {
          e.preventDefault();
          state.autocomplete.selectedIndex = (state.autocomplete.selectedIndex + 1) % len;
          renderAutocomplete();
          return;
        }
        if (e.key === "ArrowUp") {
          e.preventDefault();
          state.autocomplete.selectedIndex = (state.autocomplete.selectedIndex - 1 + len) % len;
          renderAutocomplete();
          return;
        }
        if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) {
          e.preventDefault();
          applyAutocompleteItem(state.autocomplete.selectedIndex);
          return;
        }
        if (e.key === "Escape") {
          e.preventDefault();
          closeAutocomplete();
          return;
        }
      }

      if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
        e.preventDefault();
        handleSubmit();
      }
    });

    dom.composerForm.addEventListener("submit", (e) => {
      e.preventDefault();
      handleSubmit();
    });

    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        if (state.activeSheet) closeSheets();
        else if (state.autocomplete.open) closeAutocomplete();
      }
    });
  }

  function init() {
    cacheDom();
    loadPersistedState();
    initTelegram();
    renderHeader();
    renderMessages();
    resizeComposer();
    bindEvents();
    transition("idle");

    if (state.serverUrl) {
      syncServerMetadata();
    }
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", init);
  } else {
    init();
  }
})();
