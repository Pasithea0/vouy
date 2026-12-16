#!/usr/bin/env python3
"""
Vouy Embedded Linux Browser Engine (PySide6 QtWebEngine / Chromium).

Runs a full offscreen QWebEngineView controlled over stdin/stdout JSON-lines:
- Full HTML5 / CSS3 / JS / React / Astro / Vite / localhost support
- Live JPEG frame capture into ~/.vouy/cache/preview/ for crisp GPUI rendering
- Real click, double-click, scroll, key/text input, Back/Forward/Reload
- Element Inspector mode (click element -> returns CSS selector & text)
- Live JS console log & error capture + DOM summary + PNG snapshots
"""
import base64
import hashlib
import html
import json
import math
import os
import sys
import threading
import time
from pathlib import Path

from PySide6 import QtCore, QtGui, QtWidgets
from PySide6.QtWebEngineCore import QWebEnginePage, QWebEngineProfile, QWebEngineSettings
from PySide6.QtWebEngineWidgets import QWebEngineView


CACHE_DIR = Path.home() / ".vouy" / "cache" / "preview"
CACHE_DIR.mkdir(parents=True, exist_ok=True)


class ConsolePage(QWebEnginePage):
    def __init__(self, profile, on_console):
        super().__init__(profile)
        self._on_console = on_console

    def javaScriptConsoleMessage(self, level, message, lineNumber, sourceID):
        lvl_name = "log"
        if level == QWebEnginePage.JavaScriptConsoleMessageLevel.WarningMessageLevel:
            lvl_name = "warn"
        elif level == QWebEnginePage.JavaScriptConsoleMessageLevel.ErrorMessageLevel:
            lvl_name = "error"
        src = Path(sourceID).name if sourceID else ""
        loc = f" ({src}:{lineNumber})" if src and lineNumber else ""
        self._on_console(lvl_name, f"[{lvl_name}] {message}{loc}")


class LinuxBrowserHost(QtCore.QObject):
    command_received = QtCore.Signal(dict)

    def __init__(self, instance_id: int):
        super().__init__()
        self.instance_id = instance_id
        self.width = 640
        self.height = 560
        self.visible = True
        self.loading = False
        self.inspect_mode = False
        self.console_logs: list[str] = []
        self.error_count = 0
        self.dom_summary = ""
        self.inspected_queue: list[str] = []
        self.frame_seq = 0
        self.last_frame = ""
        self.last_frame_hash = ""
        self.recent_frames: list[Path] = []
        self.last_url = ""

        self.profile = QWebEngineProfile.defaultProfile()
        self.page = ConsolePage(self.profile, self._record_console)
        self.view = QWebEngineView()
        self.view.setPage(self.page)
        self.view.setAttribute(QtCore.Qt.WidgetAttribute.WA_DontShowOnScreen, True)
        s = self.view.settings()
        s.setAttribute(QWebEngineSettings.WebAttribute.JavascriptEnabled, True)
        s.setAttribute(QWebEngineSettings.WebAttribute.LocalContentCanAccessRemoteUrls, False)
        s.setAttribute(QWebEngineSettings.WebAttribute.LocalContentCanAccessFileUrls, False)
        s.setAttribute(QWebEngineSettings.WebAttribute.LocalStorageEnabled, True)
        s.setAttribute(QWebEngineSettings.WebAttribute.WebGLEnabled, True)
        self.view.resize(self.width, self.height)
        self.view.show()

        self.view.loadStarted.connect(self._on_load_started)
        self.view.loadFinished.connect(self._on_load_finished)
        self.view.urlChanged.connect(self._on_url_changed)
        self.command_received.connect(self._handle)

        # Lightweight periodic refresh while visible (catches HMR, animations, SPA changes)
        self.idle_timer = QtCore.QTimer(self)
        self.idle_timer.setInterval(900)
        self.idle_timer.timeout.connect(self._on_idle_tick)
        self.idle_timer.start()

        self._burst_timer = QtCore.QTimer(self)
        self._burst_timer.setInterval(120)
        self._burst_timer.timeout.connect(self._on_burst_tick)
        self._burst_left = 0

    def _emit(self, payload: dict):
        sys.stdout.write(json.dumps(payload) + "\n")
        sys.stdout.flush()

    def _emit_state(self):
        hist = self.view.history()
        url = self.view.url().toString() or self.last_url
        self._emit({
            "event": "state",
            "url": url,
            "can_back": hist.canGoBack(),
            "can_forward": hist.canGoForward(),
            "loading": self.loading,
            "frame": self.last_frame,
            "errors": self.error_count,
            "console": self.console_logs[-80:],
            "dom": self.dom_summary,
            "inspected": self.inspected_queue.pop(0) if self.inspected_queue else None,
        })

    def _record_console(self, level: str, line: str):
        self.console_logs.append(line[:500])
        if len(self.console_logs) > 200:
            self.console_logs = self.console_logs[-160:]
        if level == "error":
            self.error_count += 1
        self._emit_state()

    def _capture_frame(self, force: bool = False):
        if not self.visible and not force:
            return
        try:
            pix = self.view.grab()
            if pix.isNull():
                return
            ba = QtCore.QByteArray()
            buf = QtCore.QBuffer(ba)
            buf.open(QtCore.QIODevice.OpenModeFlag.WriteOnly)
            pix.save(buf, "JPG", 86)
            raw = bytes(ba.data())
            if not raw:
                return
            digest = hashlib.blake2b(raw, digest_size=12).hexdigest()
            if digest == self.last_frame_hash and not force:
                return
            self.last_frame_hash = digest
            self.frame_seq += 1
            out = CACHE_DIR / f"live-{self.instance_id}-{self.frame_seq}.jpg"
            tmp = CACHE_DIR / f".live-{self.instance_id}-{self.frame_seq}.tmp"
            tmp.write_bytes(raw)
            os.replace(tmp, out)
            self.last_frame = str(out)
            self.recent_frames.append(out)
            while len(self.recent_frames) > 3:
                old = self.recent_frames.pop(0)
                try:
                    old.unlink(missing_ok=True)
                except Exception:
                    pass
            self._emit_state()
        except Exception:
            pass

    def _trigger_burst(self, count: int = 5):
        self._burst_left = max(self._burst_left, count)
        if not self._burst_timer.isActive():
            self._burst_timer.start()

    def _on_burst_tick(self):
        self._capture_frame()
        self._burst_left -= 1
        if self._burst_left <= 0:
            self._burst_timer.stop()

    def _on_idle_tick(self):
        if self.visible and self.last_url:
            self._capture_frame()

    def _on_load_started(self):
        self.loading = True
        self._emit_state()
        self._trigger_burst(4)

    def _on_url_changed(self, qurl: QtCore.QUrl):
        u = qurl.toString()
        if u and u != "about:blank":
            self.last_url = u
        self._emit_state()

    def _refresh_dom_summary(self):
        js = """
        (() => {
            try {
                const title = document.title || '';
                const headings = Array.from(document.querySelectorAll('h1,h2,h3'))
                    .slice(0, 12)
                    .map(h => (h.innerText || '').trim())
                    .filter(Boolean);
                const text = (document.body ? document.body.innerText : '').replace(/\\s+/g, ' ').trim().slice(0, 2600);
                return JSON.stringify({ title, url: location.href, headings, text });
            } catch (e) {
                return JSON.stringify({ error: String(e) });
            }
        })()
        """
        def cb(val):
            if isinstance(val, str):
                self.dom_summary = val
                self._emit_state()
        self.page.runJavaScript(js, cb)

    def _on_load_finished(self, _ok: bool):
        self.loading = False
        self._refresh_dom_summary()
        self._capture_frame(force=True)
        self._trigger_burst(4)

    def _handle_click(self, x: float, y: float):
        ix = max(0, min(self.width - 1, int(round(x))))
        iy = max(0, min(self.height - 1, int(round(y))))
        if self.inspect_mode:
            js = f"""
            (() => {{
                const el = document.elementFromPoint({ix}, {iy});
                if (!el) return '';
                let sel = el.tagName.toLowerCase();
                if (el.id) sel += '#' + el.id;
                else if (el.className && typeof el.className === 'string') {{
                    const cls = el.className.trim().split(/\\s+/).slice(0, 2).join('.');
                    if (cls) sel += '.' + cls;
                }}
                const text = (el.innerText || el.getAttribute('aria-label') || el.value || '').trim().slice(0, 120);
                return JSON.stringify({{ selector: sel, text }});
            }})()
            """
            def cb(val):
                if isinstance(val, str) and val:
                    self.inspect_mode = False
                    self.inspected_queue.append(val)
                    self._emit_state()
            self.page.runJavaScript(js, cb)
            return

        # Deliver real Qt mouse press/release to the WebEngine focus proxy + JS focus/click fallback
        target = self.view.focusProxy() or self.view
        pos = QtCore.QPointF(float(ix), float(iy))
        ev_down = QtGui.QMouseEvent(
            QtCore.QEvent.Type.MouseButtonPress,
            pos,
            pos,
            QtCore.Qt.MouseButton.LeftButton,
            QtCore.Qt.MouseButton.LeftButton,
            QtCore.Qt.KeyboardModifier.NoModifier,
        )
        ev_up = QtGui.QMouseEvent(
            QtCore.QEvent.Type.MouseButtonRelease,
            pos,
            pos,
            QtCore.Qt.MouseButton.LeftButton,
            QtCore.Qt.MouseButton.NoButton,
            QtCore.Qt.KeyboardModifier.NoModifier,
        )
        QtWidgets.QApplication.sendEvent(target, ev_down)
        QtWidgets.QApplication.sendEvent(target, ev_up)
        self._trigger_burst(5)
        QtCore.QTimer.singleShot(250, self._refresh_dom_summary)

    def _handle_scroll(self, x: float, y: float, dx: float, dy: float):
        if not (math.isfinite(dx) and math.isfinite(dy)):
            return
        ix = max(0, min(self.width - 1, int(round(x))))
        iy = max(0, min(self.height - 1, int(round(y))))
        sdx = max(-2000.0, min(2000.0, -dx))
        sdy = max(-2000.0, min(2000.0, -dy))
        js = f"""
        (() => {{
            let el = document.elementFromPoint({ix}, {iy});
            while (el && el !== document.body && el !== document.documentElement) {{
                const st = getComputedStyle(el);
                if ((st.overflowY === 'auto' || st.overflowY === 'scroll') && el.scrollHeight > el.clientHeight) {{
                    el.scrollBy({sdx:.1f}, {sdy:.1f});
                    return;
                }}
                el = el.parentElement;
            }}
            window.scrollBy({sdx:.1f}, {sdy:.1f});
        }})()
        """
        self.page.runJavaScript(js)
        self._trigger_burst(3)

    def _handle_key(self, text: str, key_name: str):
        target = self.view.focusProxy() or self.view
        key_map = {
            "enter": QtCore.Qt.Key.Key_Return,
            "return": QtCore.Qt.Key.Key_Return,
            "backspace": QtCore.Qt.Key.Key_Backspace,
            "delete": QtCore.Qt.Key.Key_Delete,
            "tab": QtCore.Qt.Key.Key_Tab,
            "escape": QtCore.Qt.Key.Key_Escape,
            "left": QtCore.Qt.Key.Key_Left,
            "right": QtCore.Qt.Key.Key_Right,
            "up": QtCore.Qt.Key.Key_Up,
            "down": QtCore.Qt.Key.Key_Down,
            "space": QtCore.Qt.Key.Key_Space,
        }
        qt_key = key_map.get(key_name.lower(), 0)
        if qt_key:
            ev1 = QtGui.QKeyEvent(QtCore.QEvent.Type.KeyPress, qt_key, QtCore.Qt.KeyboardModifier.NoModifier, text)
            ev2 = QtGui.QKeyEvent(QtCore.QEvent.Type.KeyRelease, qt_key, QtCore.Qt.KeyboardModifier.NoModifier, text)
            QtWidgets.QApplication.sendEvent(target, ev1)
            QtWidgets.QApplication.sendEvent(target, ev2)
        elif text:
            for ch in text:
                ev1 = QtGui.QKeyEvent(QtCore.QEvent.Type.KeyPress, 0, QtCore.Qt.KeyboardModifier.NoModifier, ch)
                ev2 = QtGui.QKeyEvent(QtCore.QEvent.Type.KeyRelease, 0, QtCore.Qt.KeyboardModifier.NoModifier, ch)
                QtWidgets.QApplication.sendEvent(target, ev1)
                QtWidgets.QApplication.sendEvent(target, ev2)
        self._trigger_burst(3)

    def _load_video(self, raw: str):
        url = QtCore.QUrl(raw)
        if not url.isValid() or url.scheme() not in ("file", "https", "http"):
            return
        local = url.isLocalFile()
        if (local and url.host()) or (not local and not url.host()):
            return
        scope = "file:" if local else "https: http:"
        settings = self.view.settings()
        settings.setAttribute(QWebEngineSettings.WebAttribute.PlaybackRequiresUserGesture, False)
        settings.setAttribute(QWebEngineSettings.WebAttribute.LocalContentCanAccessFileUrls, local)
        self.last_url = raw
        self.idle_timer.setInterval(100)
        source = html.escape(bytes(url.toEncoded()).decode("ascii"), quote=True)
        # Only the video is loaded. A URL returning HTML never becomes a page.
        script = """const video = document.querySelector('video');
        function unavailable() {
            video.hidden = true;
            document.querySelector('p').hidden = false;
        }
        video.addEventListener('error', unavailable);
        if (video.error) unavailable();"""
        digest = base64.b64encode(hashlib.sha256(script.encode()).digest()).decode("ascii")
        document = f"""<!doctype html><meta charset=utf-8>
          <meta http-equiv=Content-Security-Policy content="default-src 'none'; media-src {scope}; style-src 'unsafe-inline'; script-src 'sha256-{digest}'">
          <style>html,body,video{{margin:0;width:100%;height:100%;background:#121212}}
          p{{margin:0;padding:24px;color:#eee;font:16px sans-serif}}</style>
          <video controls autoplay playsinline src="{source}"></video>
          <p hidden>This video couldn’t play here. Try opening it externally.</p>
          <script>{script}</script>"""
        base = QtCore.QUrl.fromLocalFile(str(Path(url.toLocalFile()).parent) + "/") if local else QtCore.QUrl()
        self.page.setHtml(document, base)
        self._trigger_burst(6)

    @QtCore.Slot(dict)
    def _handle(self, cmd: dict):
        op = str(cmd.get("op", "")).lower()
        if op == "quit":
            QtWidgets.QApplication.quit()
            return
        if op == "load":
            url = str(cmd.get("url", "")).strip()
            low = url.lower()
            if url and (low.startswith("http://") or low.startswith("https://") or low.startswith("file://") or low.startswith("data:text/html")):
                self.last_url = url
                self.view.setUrl(QtCore.QUrl(url))
                self._trigger_burst(6)
        elif op == "video":
            self._load_video(str(cmd.get("url", "")))
        elif op == "reload":
            self.view.reload()
            self._trigger_burst(5)
        elif op == "back":
            self.view.back()
            self._trigger_burst(4)
        elif op == "forward":
            self.view.forward()
            self._trigger_burst(4)
        elif op == "resize":
            w = max(240, min(2200, int(cmd.get("w", self.width))))
            h = max(200, min(1600, int(cmd.get("h", self.height))))
            vis = bool(cmd.get("visible", self.visible))
            changed = (w != self.width or h != self.height)
            self.visible = vis
            if changed:
                self.width, self.height = w, h
                self.view.resize(w, h)
                self._trigger_burst(3)
        elif op == "click":
            self._handle_click(float(cmd.get("x", 0)), float(cmd.get("y", 0)))
        elif op == "scroll":
            self._handle_scroll(float(cmd.get("x", 0)), float(cmd.get("y", 0)), float(cmd.get("dx", 0)), float(cmd.get("dy", 0)))
        elif op == "key":
            self._handle_key(str(cmd.get("text", "")), str(cmd.get("key", "")))
        elif op == "console_clear":
            self.console_logs.clear()
            self.error_count = 0
            self._emit_state()
        elif op == "set_inspect":
            self.inspect_mode = bool(cmd.get("enabled", False))
        elif op == "snapshot":
            path = str(cmd.get("path", "")).strip()
            ok = False
            if path:
                try:
                    dest = Path(path)
                    dest.parent.mkdir(parents=True, exist_ok=True)
                    tmp = dest.with_suffix(".tmp.png")
                    pix = self.view.grab()
                    if not pix.isNull() and pix.save(str(tmp), "PNG"):
                        os.replace(tmp, dest)
                        ok = True
                except Exception:
                    ok = False
            self._emit({"event": "snapshot", "path": path, "ok": ok})
        elif op == "refresh_dom":
            self._refresh_dom_summary()


def main():
    instance_id = int(sys.argv[1]) if len(sys.argv) > 1 else 1
    app = QtWidgets.QApplication(sys.argv)
    app.setQuitOnLastWindowClosed(False)
    host = LinuxBrowserHost(instance_id)

    def reader():
        for raw in sys.stdin:
            line = raw.strip()
            if not line:
                continue
            try:
                cmd = json.loads(line)
                if isinstance(cmd, dict):
                    host.command_received.emit(cmd)
            except Exception:
                continue
        host.command_received.emit({"op": "quit"})

    threading.Thread(target=reader, daemon=True).start()
    sys.exit(app.exec())


if __name__ == "__main__":
    main()
