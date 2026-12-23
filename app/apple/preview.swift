import AppKit
import AVFoundation
import CoreAudio
import CoreGraphics
import Foundation
import Speech
import WebKit
import UserNotifications

@_silgen_name("vouy_objc_try")
private func vouy_objc_try(
    _ fn: @convention(c) (UnsafeMutableRawPointer?) -> Void,
    _ ctx: UnsafeMutableRawPointer?,
    _ errBuf: UnsafeMutablePointer<CChar>?,
    _ errCap: Int
) -> Int32

private final class ObjCTryBox {
    let body: () -> Void
    init(_ body: @escaping () -> Void) { self.body = body }
}

private func objcTry(_ body: () -> Void) -> String? {
    var err: String? = nil
    withoutActuallyEscaping(body) { escapingBody in
        let box = ObjCTryBox(escapingBody)
        withExtendedLifetime(box) {
            let raw = Unmanaged.passUnretained(box).toOpaque()
            var buf = [CChar](repeating: 0, count: 256)
            let ok = vouy_objc_try({ ctx in
                guard let ctx = ctx else { return }
                let b = Unmanaged<ObjCTryBox>.fromOpaque(ctx).takeUnretainedValue()
                b.body()
            }, raw, &buf, buf.count)
            if ok == 0 {
                let msg = String(cString: buf).trimmingCharacters(in: .whitespacesAndNewlines)
                err = msg.isEmpty ? "Audio device error." : msg
            }
        }
    }
    return err
}

private func hasAudioInputDevice() -> Bool {
    guard AVCaptureDevice.default(for: .audio) != nil else { return false }

    var deviceId = AudioDeviceID(kAudioObjectUnknown)
    var propSize = UInt32(MemoryLayout<AudioDeviceID>.size)
    var defaultAddr = AudioObjectPropertyAddress(
        mSelector: kAudioHardwarePropertyDefaultInputDevice,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    let status = AudioObjectGetPropertyData(
        AudioObjectID(kAudioObjectSystemObject),
        &defaultAddr,
        0,
        nil,
        &propSize,
        &deviceId
    )
    if status != noErr || deviceId == AudioDeviceID(kAudioObjectUnknown) {
        return false
    }

    var streamAddr = AudioObjectPropertyAddress(
        mSelector: kAudioDevicePropertyStreamConfiguration,
        mScope: kAudioDevicePropertyScopeInput,
        mElement: kAudioObjectPropertyElementMain
    )
    var dataSize: UInt32 = 0
    guard AudioObjectGetPropertyDataSize(deviceId, &streamAddr, 0, nil, &dataSize) == noErr,
          dataSize >= UInt32(MemoryLayout<AudioBufferList>.size) else {
        return false
    }

    let rawPtr = UnsafeMutableRawPointer.allocate(
        byteCount: Int(dataSize),
        alignment: MemoryLayout<AudioBufferList>.alignment
    )
    defer { rawPtr.deallocate() }
    let listPtr = rawPtr.assumingMemoryBound(to: AudioBufferList.self)
    guard AudioObjectGetPropertyData(deviceId, &streamAddr, 0, nil, &dataSize, listPtr) == noErr else {
        return false
    }
    let buffers = UnsafeMutableAudioBufferListPointer(listPtr)
    var channels: UInt32 = 0
    for buf in buffers {
        channels += buf.mNumberChannels
    }
    return channels > 0
}

private final class PreviewHost: NSObject, WKNavigationDelegate, WKScriptMessageHandler {
    let webView: WKWebView
    var currentURL: String = ""
    var loading: Bool = false
    var consoleEntries: [String] = []
    var errorCount: Int32 = 0
    var inspectedJSON: String = ""
    var inspectActive: Bool = false

    override init() {
        let config = WKWebViewConfiguration()
        config.preferences.setValue(true, forKey: "developerExtrasEnabled")
        let css = "::-webkit-scrollbar{display:none!important;width:0!important;height:0!important}html,body{scrollbar-width:none!important}"
        let js = """
        (function(){
          var s=document.createElement('style');
          s.textContent="\(css)";
          (document.head||document.documentElement).appendChild(s);
          function send(lvl,args){
            try{
              var txt=Array.prototype.slice.call(args).map(function(a){
                if(typeof a==='string') return a;
                try{return JSON.stringify(a);}catch(e){return String(a);}
              }).join(' ');
              window.webkit.messageHandlers.vouyConsole.postMessage({level:lvl,text:txt.slice(0,500)});
            }catch(e){}
          }
          ['log','warn','error'].forEach(function(lvl){
            var orig=console[lvl];
            console[lvl]=function(){send(lvl,arguments);if(orig)return orig.apply(console,arguments);};
          });
          window.addEventListener('error',function(ev){
            send('error',[ev.message+' ('+(ev.filename||'')+':'+(ev.lineno||0)+')']);
          });
          window.addEventListener('unhandledrejection',function(ev){
            send('error',['Unhandled rejection: '+(ev.reason&&ev.reason.message?ev.reason.message:String(ev.reason))]);
          });
          var box=null,active=false;
          function cssPath(el){
            if(!el||el.nodeType!==1)return '';
            if(el.id)return '#'+el.id;
            var parts=[],cur=el;
            while(cur&&cur.nodeType===1&&parts.length<4){
              var tag=cur.tagName.toLowerCase();
              if(cur.id){parts.unshift('#'+cur.id);break;}
              var cls=(typeof cur.className==='string'?cur.className.trim().split(/\\s+/).slice(0,2).join('.'):'');
              parts.unshift(cls?tag+'.'+cls:tag);
              cur=cur.parentElement;
            }
            return parts.join(' > ');
          }
          function ensureBox(){
            if(box)return box;
            box=document.createElement('div');
            box.style.cssText='position:fixed;pointer-events:none;z-index:2147483647;border:2px solid #3b82f6;background:rgba(59,130,246,0.12);border-radius:4px;display:none;transition:all 40ms ease;';
            document.documentElement.appendChild(box);
            return box;
          }
          function onMove(ev){
            if(!active)return;
            var el=document.elementFromPoint(ev.clientX,ev.clientY);
            if(!el||el===box)return;
            var r=el.getBoundingClientRect();
            var b=ensureBox();
            b.style.display='block';
            b.style.left=r.left+'px';b.style.top=r.top+'px';b.style.width=r.width+'px';b.style.height=r.height+'px';
          }
          function onClick(ev){
            if(!active)return;
            ev.preventDefault();ev.stopPropagation();
            var el=document.elementFromPoint(ev.clientX,ev.clientY);
            window.__vouySetInspect(false);
            if(!el)return;
            var r=el.getBoundingClientRect();
            var info={
              selector:cssPath(el),
              tag:el.tagName.toLowerCase(),
              text:(el.innerText||el.textContent||'').trim().slice(0,160),
              rect:{x:Math.round(r.left),y:Math.round(r.top),w:Math.round(r.width),h:Math.round(r.height)}
            };
            try{window.webkit.messageHandlers.vouyInspect.postMessage(JSON.stringify(info));}catch(e){}
          }
          window.__vouySetInspect=function(on){
            active=!!on;
            if(active){
              document.addEventListener('mousemove',onMove,true);
              document.addEventListener('click',onClick,true);
            }else{
              document.removeEventListener('mousemove',onMove,true);
              document.removeEventListener('click',onClick,true);
              if(box)box.style.display='none';
            }
          };
        })();
        """
        config.userContentController.addUserScript(WKUserScript(source: js, injectionTime: .atDocumentStart, forMainFrameOnly: false))
        let wv = WKWebView(frame: .zero, configuration: config)
        wv.setValue(true, forKey: "drawsBackground")
        wv.wantsLayer = true
        self.webView = wv
        super.init()
        applySurfaceStyle(relativeTo: nil)
        config.userContentController.add(self, name: "vouyConsole")
        config.userContentController.add(self, name: "vouyInspect")
        wv.navigationDelegate = self
    }

    private var lastDarkMode: Bool? = nil

    func applySurfaceStyle(relativeTo parent: NSView?) {
        let appearance = parent?.effectiveAppearance ?? webView.effectiveAppearance
        let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        if let layer = webView.layer {
            if layer.cornerRadius != 12 {
                layer.cornerRadius = 12
            }
            if !layer.masksToBounds {
                layer.masksToBounds = true
            }
            if #available(macOS 10.15, *) {
                if layer.cornerCurve != .continuous {
                    layer.cornerCurve = .continuous
                }
            }
        }
        if lastDarkMode != isDark {
            lastDarkMode = isDark
            let bg = isDark
                ? NSColor(srgbRed: 0.08, green: 0.08, blue: 0.09, alpha: 1.0)
                : NSColor.white
            webView.layer?.backgroundColor = bg.cgColor
            if #available(macOS 12.0, *) {
                webView.underPageBackgroundColor = bg
            }
        }
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        if message.name == "vouyConsole", let dict = message.body as? [String: Any] {
            let level = (dict["level"] as? String) ?? "log"
            let text = (dict["text"] as? String) ?? ""
            if level == "error" {
                errorCount += 1
            }
            consoleEntries.append("[\(level)] \(text)")
            if consoleEntries.count > 80 {
                consoleEntries.removeFirst(consoleEntries.count - 80)
            }
        } else if message.name == "vouyInspect", let json = message.body as? String {
            inspectedJSON = json
            inspectActive = false
        }
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        loading = true
        consoleEntries.removeAll()
        errorCount = 0
        inspectActive = false
        if let u = webView.url?.absoluteString {
            currentURL = u
        }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        loading = false
        if let u = webView.url?.absoluteString {
            currentURL = u
        }
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        loading = false
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        loading = false
    }
}

private var nextID: Int64 = 1
private var hosts: [Int64: PreviewHost] = [:]

@_cdecl("vouy_preview_create")
public func vouyPreviewCreate(_ nsViewPtr: UnsafeMutableRawPointer?) -> Int64 {
    guard let ptr = nsViewPtr else { return 0 }
    let parent = Unmanaged<NSView>.fromOpaque(ptr).takeUnretainedValue()
    let host = PreviewHost()
    host.webView.isHidden = true
    parent.addSubview(host.webView)
    host.applySurfaceStyle(relativeTo: parent)
    let id = nextID
    nextID += 1
    hosts[id] = host
    return id
}

private func restoreParentFirstResponder(_ wv: WKWebView) {
    guard let win = wv.window, let parent = wv.superview else { return }
    if let resp = win.firstResponder as? NSView, resp === wv || resp.isDescendant(of: wv) {
        win.makeFirstResponder(parent)
    }
}

@_cdecl("vouy_preview_set_frame")
public func vouyPreviewSetFrame(
    _ id: Int64,
    _ nsViewPtr: UnsafeMutableRawPointer?,
    _ x: Double,
    _ y: Double,
    _ w: Double,
    _ h: Double,
    _ visible: Bool
) {
    guard let host = hosts[id] else { return }
    let wv = host.webView
    if !visible || w < 2 || h < 2 {
        restoreParentFirstResponder(wv)
        if !wv.isHidden {
            wv.isHidden = true
        }
        return
    }
    if let ptr = nsViewPtr {
        let parent = Unmanaged<NSView>.fromOpaque(ptr).takeUnretainedValue()
        if wv.superview !== parent {
            parent.addSubview(wv)
        }
        host.applySurfaceStyle(relativeTo: parent)
        let fy = parent.isFlipped ? y : (Double(parent.bounds.height) - y - h)
        let rect = NSRect(x: x, y: fy, width: w, height: h)
        if wv.frame != rect {
            wv.frame = rect
        }
    }
    if wv.isHidden {
        wv.isHidden = false
    }
}

@_cdecl("vouy_preview_load")
public func vouyPreviewLoad(_ id: Int64, _ urlPtr: UnsafePointer<CChar>?) {
    guard let host = hosts[id], let urlPtr else { return }
    let raw = String(cString: urlPtr).trimmingCharacters(in: .whitespacesAndNewlines)
    guard !raw.isEmpty, let url = URL(string: raw) else { return }
    host.currentURL = url.absoluteString
    if url.isFileURL {
        let dir = url.deletingLastPathComponent()
        host.webView.loadFileURL(url, allowingReadAccessTo: dir)
    } else {
        host.webView.load(URLRequest(url: url))
    }
}

@_cdecl("vouy_preview_reload")
public func vouyPreviewReload(_ id: Int64) {
    hosts[id]?.webView.reload()
}

@_cdecl("vouy_preview_back")
public func vouyPreviewBack(_ id: Int64) {
    hosts[id]?.webView.goBack()
}

@_cdecl("vouy_preview_forward")
public func vouyPreviewForward(_ id: Int64) {
    hosts[id]?.webView.goForward()
}

@_cdecl("vouy_preview_state")
public func vouyPreviewState(_ id: Int64, _ flagsOut: UnsafeMutablePointer<Int32>?, _ buf: UnsafeMutablePointer<CChar>?, _ cap: Int) -> Int {
    guard let host = hosts[id] else { return 0 }
    let wv = host.webView
    var flags: Int32 = 0
    if wv.canGoBack { flags |= 1 }
    if wv.canGoForward { flags |= 2 }
    if host.loading || wv.isLoading { flags |= 4 }
    flagsOut?.pointee = flags
    let s = wv.url?.absoluteString ?? host.currentURL
    let bytes = Array(s.utf8)
    let n = min(bytes.count, max(0, cap - 1))
    if let buf, cap > 0 {
        for i in 0..<n {
            buf[i] = CChar(bitPattern: bytes[i])
        }
        buf[n] = 0
    }
    return n
}

@_cdecl("vouy_preview_destroy")
public func vouyPreviewDestroy(_ id: Int64) {
    guard let host = hosts.removeValue(forKey: id) else { return }
    restoreParentFirstResponder(host.webView)
    host.webView.configuration.userContentController.removeScriptMessageHandler(forName: "vouyConsole")
    host.webView.configuration.userContentController.removeScriptMessageHandler(forName: "vouyInspect")
    host.webView.removeFromSuperview()
}

private func writeUtf8(_ s: String, _ buf: UnsafeMutablePointer<CChar>?, _ cap: Int) -> Int {
    let bytes = Array(s.utf8)
    let n = min(bytes.count, max(0, cap - 1))
    if let buf, cap > 0 {
        for i in 0..<n {
            buf[i] = CChar(bitPattern: bytes[i])
        }
        buf[n] = 0
    }
    return n
}

@_cdecl("vouy_preview_console")
public func vouyPreviewConsole(_ id: Int64, _ buf: UnsafeMutablePointer<CChar>?, _ cap: Int) -> Int {
    guard let host = hosts[id] else { return 0 }
    return writeUtf8(host.consoleEntries.joined(separator: "\n"), buf, cap)
}

@_cdecl("vouy_preview_console_clear")
public func vouyPreviewConsoleClear(_ id: Int64) {
    guard let host = hosts[id] else { return }
    host.consoleEntries.removeAll()
    host.errorCount = 0
}

@_cdecl("vouy_preview_error_count")
public func vouyPreviewErrorCount(_ id: Int64) -> Int32 {
    return hosts[id]?.errorCount ?? 0
}

@_cdecl("vouy_preview_set_inspect")
public func vouyPreviewSetInspect(_ id: Int64, _ enabled: Bool) {
    guard let host = hosts[id] else { return }
    host.inspectActive = enabled
    host.webView.evaluateJavaScript("window.__vouySetInspect && window.__vouySetInspect(\(enabled ? "true" : "false"))", completionHandler: nil)
}

@_cdecl("vouy_preview_take_inspected")
public func vouyPreviewTakeInspected(_ id: Int64, _ buf: UnsafeMutablePointer<CChar>?, _ cap: Int) -> Int {
    guard let host = hosts[id], !host.inspectedJSON.isEmpty else { return 0 }
    let out = host.inspectedJSON
    host.inspectedJSON = ""
    return writeUtf8(out, buf, cap)
}

@_cdecl("vouy_preview_snapshot")
public func vouyPreviewSnapshot(_ id: Int64, _ pathPtr: UnsafePointer<CChar>?) -> Int32 {
    guard let p = pathPtr else { return 0 }
    let path = String(cString: p)
    if Thread.isMainThread {
        return 0
    }
    let sem = DispatchSemaphore(value: 0)
    var ok: Int32 = 0
    DispatchQueue.main.async {
        guard let host = hosts[id] else {
            sem.signal()
            return
        }
        host.webView.takeSnapshot(with: nil) { image, _ in
            if let img = image,
               let tiff = img.tiffRepresentation,
               let rep = NSBitmapImageRep(data: tiff),
               let png = rep.representation(using: .png, properties: [:]) {
                do {
                    try png.write(to: URL(fileURLWithPath: path))
                    ok = 1
                } catch {}
            }
            sem.signal()
        }
    }
    _ = sem.wait(timeout: .now() + 2.5)
    return ok
}

@_cdecl("vouy_preview_dom_summary")
public func vouyPreviewDomSummary(_ id: Int64, _ buf: UnsafeMutablePointer<CChar>?, _ cap: Int) -> Int {
    if Thread.isMainThread {
        return 0
    }
    let script = """
    (function(){
      var hs=Array.prototype.slice.call(document.querySelectorAll('h1,h2,h3')).slice(0,12).map(function(h){return h.tagName.toLowerCase()+': '+(h.innerText||'').trim().slice(0,80);});
      var txt=(document.body&&document.body.innerText?document.body.innerText:'').replace(/\\s+/g,' ').trim().slice(0,1200);
      return JSON.stringify({url:location.href,title:document.title||'',headings:hs,text:txt,links:document.links?document.links.length:0});
    })();
    """
    let sem = DispatchSemaphore(value: 0)
    var result = ""
    DispatchQueue.main.async {
        guard let host = hosts[id] else {
            sem.signal()
            return
        }
        host.webView.evaluateJavaScript(script) { val, _ in
            if let s = val as? String {
                result = s
            }
            sem.signal()
        }
    }
    _ = sem.wait(timeout: .now() + 2.0)
    return writeUtf8(result, buf, cap)
}

final class StatusTarget: NSObject {
    var callback: (@convention(c) (Int32) -> Void)?
    @objc func pick(_ sender: NSMenuItem) { callback?(Int32(sender.tag)) }
}

private var statusItem: NSStatusItem?
private let statusTarget = StatusTarget()
private var statusInfo: NSMenuItem?

@_cdecl("vouy_status_install")
public func vouyStatusInstall(_ png: UnsafePointer<UInt8>?, _ len: Int, _ labels: UnsafePointer<CChar>?, _ cb: (@convention(c) (Int32) -> Void)?) {
    let names = labels.map { String(cString: $0) }?.components(separatedBy: "\n") ?? []
    let data = png.map { Data(bytes: $0, count: len) }
    DispatchQueue.main.async {
        statusTarget.callback = cb
        let item = statusItem ?? NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        if let d = data, let img = NSImage(data: d) {
            img.size = NSSize(width: 18, height: 18)
            img.isTemplate = true
            item.button?.image = img
            item.button?.imagePosition = .imageLeading
        }
        let menu = NSMenu()
        let info = NSMenuItem(title: names.first ?? "", action: nil, keyEquivalent: "")
        info.isEnabled = false
        menu.addItem(info)
        menu.addItem(NSMenuItem.separator())
        for (at, tag) in [(1, 1), (2, 2), (5, 4), (3, 3)] where at < names.count {
            let m = NSMenuItem(title: names[at], action: #selector(StatusTarget.pick(_:)), keyEquivalent: "")
            m.target = statusTarget
            m.tag = tag
            menu.addItem(m)
        }
        menu.addItem(NSMenuItem.separator())
        if names.count > 4 {
            let q = NSMenuItem(title: names[4], action: #selector(StatusTarget.pick(_:)), keyEquivalent: "")
            q.target = statusTarget
            q.tag = 9
            menu.addItem(q)
        }
        item.menu = menu
        statusInfo = info
        statusItem = item
    }
}

@_cdecl("vouy_status_set")
public func vouyStatusSet(_ text: UnsafePointer<CChar>?, _ running: Int32) {
    let t = text.map { String(cString: $0) } ?? ""
    DispatchQueue.main.async {
        statusInfo?.title = t
        statusItem?.button?.title = running > 0 ? " \(running)" : ""
    }
}

@_cdecl("vouy_status_remove")
public func vouyStatusRemove() {
    DispatchQueue.main.async {
        if let item = statusItem { NSStatusBar.system.removeStatusItem(item) }
        statusItem = nil
        statusInfo = nil
    }
}


private var vouyNotifyAsked = false
private let vouyNotifyDelegate = VouyNotifyDelegate()

/// Tells the app which task a clicked notification belongs to.
private final class VouyNotifyDelegate: NSObject, UNUserNotificationCenterDelegate {
    var clicked: (@convention(c) (UnsafePointer<CChar>) -> Void)?

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse, withCompletionHandler done: @escaping () -> Void) {
        if response.actionIdentifier == UNNotificationDefaultActionIdentifier, let id = response.notification.request.content.userInfo["session"] as? String, !id.isEmpty {
            id.withCString { clicked?($0) }
        }
        done()
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler show: @escaping (UNNotificationPresentationOptions) -> Void) {
        show([.banner, .sound])
    }
}

private func inBundle() -> Bool {
    Bundle.main.bundleIdentifier != nil && Bundle.main.bundleURL.pathExtension == "app"
}

@_cdecl("vouy_notify_clicks")
public func vouy_notify_clicks(_ cb: @escaping @convention(c) (UnsafePointer<CChar>) -> Void) {
    guard inBundle() else { return }
    vouyNotifyDelegate.clicked = cb
    UNUserNotificationCenter.current().delegate = vouyNotifyDelegate
}

@_cdecl("vouy_notify")
public func vouy_notify(_ title: UnsafePointer<CChar>, _ body: UnsafePointer<CChar>, _ session: UnsafePointer<CChar>, _ quiet: Int32) -> Int32 {
    guard inBundle() else { return 0 }
    let t = String(cString: title)
    let b = String(cString: body)
    let id = String(cString: session)
    let center = UNUserNotificationCenter.current()
    let send = {
        let content = UNMutableNotificationContent()
        content.title = t
        content.body = b
        content.sound = quiet == 0 ? .default : nil
        if !id.isEmpty {
            content.userInfo = ["session": id]
            content.threadIdentifier = id
        }
        // One per task: a newer one takes the place of the last.
        center.add(UNNotificationRequest(identifier: id.isEmpty ? UUID().uuidString : id, content: content, trigger: nil))
    }
    if vouyNotifyAsked {
        send()
    } else {
        vouyNotifyAsked = true
        center.requestAuthorization(options: [.alert, .sound]) { ok, _ in
            if ok { send() }
        }
    }
    return 1
}

private var glassViews: [Int: NSView] = [:]

@_cdecl("vouy_apply_native_glass")
public func vouyApplyNativeGlass(_ nsViewPtr: UnsafeMutableRawPointer?, _ enabled: Bool) {
    guard let ptr = nsViewPtr else { return }
    let parent = Unmanaged<NSView>.fromOpaque(ptr).takeUnretainedValue()
    let key = Int(bitPattern: ptr)
    DispatchQueue.main.async {
        if !enabled {
            glassViews.removeValue(forKey: key)?.removeFromSuperview()
            return
        }
        if glassViews[key] != nil {
            return
        }
        let view: NSView
        if #available(macOS 26.0, *) {
            let g = NSGlassEffectView(frame: parent.bounds)
            g.autoresizingMask = [.width, .height]
            view = g
        } else {
            let v = NSVisualEffectView(frame: parent.bounds)
            v.material = .hudWindow
            v.blendingMode = .behindWindow
            v.state = .active
            v.autoresizingMask = [.width, .height]
            view = v
        }
        parent.addSubview(view, positioned: .below, relativeTo: nil)
        glassViews[key] = view
    }
}

@_cdecl("vouy_screen_capture_allowed")
public func vouyScreenCaptureAllowed() -> Int32 {
    return CGPreflightScreenCaptureAccess() ? 1 : 0
}

@_cdecl("vouy_request_screen_capture")
public func vouyRequestScreenCapture() -> Int32 {
    return CGRequestScreenCaptureAccess() ? 1 : 0
}

private final class GlideVoiceHost: NSObject, AVSpeechSynthesizerDelegate {
    static let shared = GlideVoiceHost()
    private let lock = NSLock()
    private let synth = AVSpeechSynthesizer()
    private var engine: AVAudioEngine?
    private var configObserver: NSObjectProtocol?
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var task: SFSpeechRecognitionTask?
    var language = "en-US"
    private var recognizer: SFSpeechRecognizer?
    private var ttsProcess: Process?
    private var playProcess: Process?
    private var speechEpoch: Int64 = 0

    private var listenEpoch: UInt64 = 0
    private var listening: Bool = false
    private var speaking: Bool = false
    private var hasError: Bool = false
    private var taskActive: Bool = false
    private var audioLevel: Float = 0.0
    private var lastSpeechMs: Int64 = 0
    private var transcript: String = ""
    private var committedPrefix: String = ""
    private var lastTaskText: String = ""
    private var recentBuffers: [AVAudioPCMBuffer] = []
    private let maxRecentBuffers = 12
    private var errorText: String = ""

    private func joinTranscript(_ a: String, _ b: String) -> String {
        let ta = a.trimmingCharacters(in: .whitespacesAndNewlines)
        let tb = b.trimmingCharacters(in: .whitespacesAndNewlines)
        if ta.isEmpty { return tb }
        if tb.isEmpty { return ta }
        return ta + " " + tb
    }

    private func sharesMeaningfulPrefix(_ prev: String, _ curr: String) -> Bool {
        let p = prev.lowercased()
        let c = curr.lowercased()
        if c.isEmpty { return true }
        if c.count >= 4 && p.hasPrefix(c) { return true }
        var common = 0
        for (a, b) in zip(p, c) {
            if a == b { common += 1 } else { break }
        }
        let threshold = min(6, max(3, p.count / 2))
        return common >= threshold
    }

    private func clonePCMBuffer(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
        guard let copy = AVAudioPCMBuffer(pcmFormat: buffer.format, frameCapacity: buffer.frameLength) else {
            return nil
        }
        copy.frameLength = buffer.frameLength
        let channels = Int(buffer.format.channelCount)
        let frames = Int(buffer.frameLength)
        if let src = buffer.floatChannelData, let dst = copy.floatChannelData {
            for ch in 0..<channels {
                memcpy(dst[ch], src[ch], frames * MemoryLayout<Float>.size)
            }
            return copy
        }
        if let src = buffer.int16ChannelData, let dst = copy.int16ChannelData {
            for ch in 0..<channels {
                memcpy(dst[ch], src[ch], frames * MemoryLayout<Int16>.size)
            }
            return copy
        }
        if let src = buffer.int32ChannelData, let dst = copy.int32ChannelData {
            for ch in 0..<channels {
                memcpy(dst[ch], src[ch], frames * MemoryLayout<Int32>.size)
            }
            return copy
        }
        return nil
    }

    override init() {
        super.init()
        synth.delegate = self
    }

    private func nowMs() -> Int64 {
        return Int64(Date().timeIntervalSince1970 * 1000.0)
    }

    func startListening() -> Int32 {
        lock.lock()
        listenEpoch &+= 1
        let epoch = listenEpoch
        let already = listening
        hasError = false
        errorText = ""
        lock.unlock()
        if already { return 1 }

        func current(_ host: GlideVoiceHost) -> Bool {
            host.lock.lock()
            defer { host.lock.unlock() }
            return host.listenEpoch == epoch
        }
        SFSpeechRecognizer.requestAuthorization { [weak self] status in
            guard let self = self else { return }
            guard current(self) else { return }
            if status != .authorized {
                self.setError("Enable Speech Recognition for Vouy in System Settings.")
                return
            }
            AVCaptureDevice.requestAccess(for: .audio) { granted in
                guard current(self) else { return }
                if !granted {
                    self.setError("Enable Microphone for Vouy in System Settings.")
                    return
                }
                DispatchQueue.main.async {
                    guard current(self) else { return }
                    self.beginEngine()
                }
            }
        }
        return 1
    }

    private func setError(_ msg: String) {
        lock.lock()
        listening = false
        hasError = true
        errorText = msg
        audioLevel = 0.0
        lock.unlock()
    }

    private func beginEngine() {
        if !hasAudioInputDevice() {
            setError("No microphone connected.")
            return
        }
        guard let rec = SFSpeechRecognizer(locale: Locale(identifier: language)),
              rec.isAvailable else {
            setError("Speech recognition unavailable for \(language). Check macOS Dictation settings.")
            return
        }
        self.recognizer = rec
        if self.engine == nil {
            let audioEngine = AVAudioEngine()
            var formatInvalid = false
            if let objcErr = objcTry({
                let inputNode = audioEngine.inputNode
                let inFmt = inputNode.inputFormat(forBus: 0)
                let outFmt = inputNode.outputFormat(forBus: 0)
                if inFmt.sampleRate <= 0 || inFmt.channelCount == 0 ||
                   outFmt.sampleRate <= 0 || outFmt.channelCount == 0 {
                    formatInvalid = true
                    return
                }
                inputNode.removeTap(onBus: 0)
                inputNode.installTap(onBus: 0, bufferSize: 1024, format: outFmt) { [weak self] buffer, _ in
                    guard let self = self else { return }
                    guard let ch = buffer.floatChannelData?[0] else { return }
                    let frames = Int(buffer.frameLength)
                    if frames <= 0 { return }
                    var sum: Float = 0.0
                    for i in 0..<frames {
                        let s = ch[i]
                        sum += s * s
                    }
                    let rms = sqrt(sum / Float(frames))
                    let norm = min(1.0, max(0.0, rms * 11.0))

                    self.lock.lock()
                    let isSpeaking = self.speaking
                    let isListening = self.listening
                    let hasTask = self.taskActive
                    let currentReq = self.request
                    self.audioLevel = isSpeaking ? 0.0 : (self.audioLevel * 0.62 + norm * 0.38)
                    self.lock.unlock()

                    if !isListening || isSpeaking {
                        return
                    }
                    if let copy = self.clonePCMBuffer(buffer) {
                        self.lock.lock()
                        self.recentBuffers.append(copy)
                        if self.recentBuffers.count > self.maxRecentBuffers {
                            self.recentBuffers.removeFirst(self.recentBuffers.count - self.maxRecentBuffers)
                        }
                        self.lock.unlock()
                    }
                    if let req = currentReq {
                        req.append(buffer)
                    } else if rms > 0.014 && !hasTask {
                        self.lock.lock()
                        if !self.taskActive && self.listening && !self.speaking {
                            self.taskActive = true
                            self.lock.unlock()
                            DispatchQueue.main.async {
                                self.lock.lock()
                                let ready = self.listening && !self.speaking && self.taskActive
                                self.lock.unlock()
                                if ready { self.startRecognitionTask() }
                            }
                        } else {
                            self.lock.unlock()
                        }
                    }
                }
                audioEngine.prepare()
            }) {
                setError("Microphone unavailable: \(objcErr)")
                return
            }
            if formatInvalid {
                setError("No microphone connected.")
                return
            }
            do {
                try audioEngine.start()
            } catch {
                _ = objcTry {
                    audioEngine.inputNode.removeTap(onBus: 0)
                }
                setError("Could not start microphone: \(error.localizedDescription)")
                return
            }
            if let obs = configObserver {
                NotificationCenter.default.removeObserver(obs)
                configObserver = nil
            }
            configObserver = NotificationCenter.default.addObserver(
                forName: .AVAudioEngineConfigurationChange,
                object: audioEngine,
                queue: .main
            ) { [weak self] _ in
                guard let self = self else { return }
                self.lock.lock()
                let active = self.listening
                self.lock.unlock()
                if active {
                    self.stopListeningInternal()
                    self.setError("Microphone disconnected.")
                }
            }
            self.engine = audioEngine
        }
        lock.lock()
        self.listening = true
        self.hasError = false
        self.errorText = ""
        lock.unlock()
        startRecognitionTask()
    }

    private func endRecognitionTaskOnly() {
        lock.lock()
        let old = request
        request = nil
        taskActive = false
        lock.unlock()
        old?.endAudio()
        task?.cancel()
        task = nil
    }

    private func startRecognitionTask() {
        endRecognitionTaskOnly()
        guard let rec = self.recognizer, rec.isAvailable else { return }
        let req = SFSpeechAudioBufferRecognitionRequest()
        req.requiresOnDeviceRecognition = rec.supportsOnDeviceRecognition
        req.shouldReportPartialResults = true
        if #available(macOS 13.0, *) { req.addsPunctuation = true }
        req.taskHint = .dictation
        req.contextualStrings = ["Vouy", "Glide", "GitHub", "Xcode", "SwiftUI", "TypeScript", "macOS", "Codex"]
        lock.lock()
        let replay = self.recentBuffers
        self.recentBuffers.removeAll(keepingCapacity: true)
        lock.unlock()
        for buf in replay {
            req.append(buf)
        }
        lock.lock()
        self.committedPrefix = self.transcript
        self.lastTaskText = ""
        self.request = req
        self.taskActive = true
        lock.unlock()

        let transientCodes: Set<Int> = [1110, 216, 203, 209, 301]
        self.task = rec.recognitionTask(with: req) { [weak self, weak req] result, err in
            DispatchQueue.main.async {
                guard let self, let req, self.request === req else { return }
                if let res = result {
                    let text = res.bestTranscription.formattedString.trimmingCharacters(in: .whitespacesAndNewlines)
                    self.lock.lock()
                    if !text.isEmpty {
                        if !self.lastTaskText.isEmpty && text.count < self.lastTaskText.count && !self.sharesMeaningfulPrefix(self.lastTaskText, text) {
                            self.committedPrefix = self.joinTranscript(self.committedPrefix, self.lastTaskText)
                        }
                        self.lastTaskText = text
                        let combined = self.joinTranscript(self.committedPrefix, text)
                        if self.transcript != combined {
                            self.transcript = combined
                            self.lastSpeechMs = self.nowMs()
                        }
                    }
                    self.lock.unlock()
                }
                if result?.isFinal == true || err != nil {
                    self.endRecognitionTaskOnly()
                    if let error = err as NSError?, !transientCodes.contains(error.code) {
                        self.stopListeningInternal()
                        self.setError(error.localizedDescription)
                    } else {
                        self.lock.lock()
                        let shouldRestart = self.listening && !self.speaking
                        self.lock.unlock()
                        if shouldRestart {
                            self.startRecognitionTask()
                        }
                    }
                }
            }
        }
    }

    private func stopListeningInternal() {
        endRecognitionTaskOnly()
        lock.lock()
        recentBuffers.removeAll(keepingCapacity: true)
        lock.unlock()
        if let obs = configObserver {
            NotificationCenter.default.removeObserver(obs)
            configObserver = nil
        }
        if let eng = engine {
            _ = objcTry {
                eng.inputNode.removeTap(onBus: 0)
            }
            eng.stop()
        }
        engine = nil
        recognizer = nil
    }

    func stopListening() {
        lock.lock()
        listenEpoch &+= 1
        listening = false
        audioLevel = 0.0
        lock.unlock()
        DispatchQueue.main.async {
            self.stopListeningInternal()
        }
    }

    func clearTranscript() {
        lock.lock()
        transcript = ""
        committedPrefix = ""
        lastTaskText = ""
        lastSpeechMs = 0
        recentBuffers.removeAll(keepingCapacity: true)
        let wasListening = listening
        let epoch = listenEpoch
        lock.unlock()
        if wasListening {
            DispatchQueue.main.async {
                self.lock.lock()
                let stillSame = self.listening && self.listenEpoch == epoch
                self.lock.unlock()
                if stillSame {
                    self.endRecognitionTaskOnly()
                }
            }
        }
    }

    func speak(_ text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.isEmpty { return }

        lock.lock()
        speechEpoch += 1
        let myEpoch = speechEpoch
        speaking = true
        lock.unlock()

        DispatchQueue.main.async {
            self.endRecognitionTaskOnly()
            self.killExternalTTS()
            if self.synth.isSpeaking {
                self.synth.stopSpeaking(at: .immediate)
            }
        }

        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let edgeBin = "\(home)/.vouy/voice-venv/bin/edge-tts"
        if language.hasPrefix("en") && FileManager.default.isExecutableFile(atPath: edgeBin) {
            DispatchQueue.global(qos: .userInitiated).async {
                let mp3 = NSTemporaryDirectory() + "vouy-glide-\(myEpoch).mp3"
                let gen = Process()
                gen.executableURL = URL(fileURLWithPath: edgeBin)
                gen.arguments = ["--voice", "en-US-AvaMultilingualNeural", "--rate", "+6%", "--text", trimmed, "--write-media", mp3]
                gen.standardOutput = Pipe()
                gen.standardError = Pipe()
                self.lock.lock()
                if self.speechEpoch != myEpoch {
                    self.lock.unlock()
                    return
                }
                self.ttsProcess = gen
                self.lock.unlock()

                do {
                    try gen.run()
                    gen.waitUntilExit()
                } catch {
                    self.fallbackSpeak(trimmed, epoch: myEpoch)
                    return
                }

                self.lock.lock()
                let cancelled = (self.speechEpoch != myEpoch)
                self.ttsProcess = nil
                self.lock.unlock()
                if cancelled {
                    try? FileManager.default.removeItem(atPath: mp3)
                    return
                }
                if gen.terminationStatus != 0 || !FileManager.default.fileExists(atPath: mp3) {
                    self.fallbackSpeak(trimmed, epoch: myEpoch)
                    return
                }

                let play = Process()
                play.executableURL = URL(fileURLWithPath: "/usr/bin/afplay")
                play.arguments = [mp3]
                self.lock.lock()
                if self.speechEpoch != myEpoch {
                    self.lock.unlock()
                    try? FileManager.default.removeItem(atPath: mp3)
                    return
                }
                self.playProcess = play
                self.lock.unlock()

                do {
                    try play.run()
                    play.waitUntilExit()
                } catch {}
                try? FileManager.default.removeItem(atPath: mp3)

                self.lock.lock()
                if self.speechEpoch == myEpoch {
                    self.playProcess = nil
                    self.speaking = false
                }
                self.lock.unlock()
            }
            return
        }

        fallbackSpeak(trimmed, epoch: myEpoch)
    }

    private func fallbackSpeak(_ trimmed: String, epoch: Int64) {
        DispatchQueue.main.async {
            self.lock.lock()
            if self.speechEpoch != epoch {
                self.lock.unlock()
                return
            }
            self.lock.unlock()
            let utterance = AVSpeechUtterance(string: trimmed)
            let voices = AVSpeechSynthesisVoice.speechVoices()
            let matches = voices.filter { $0.language == self.language }
            utterance.voice = matches.max { $0.quality.rawValue < $1.quality.rawValue }
                ?? AVSpeechSynthesisVoice(language: self.language)
            utterance.rate = AVSpeechUtteranceDefaultSpeechRate * 1.04
            self.synth.speak(utterance)
        }
    }

    private func killExternalTTS() {
        lock.lock()
        let t = ttsProcess
        let p = playProcess
        ttsProcess = nil
        playProcess = nil
        lock.unlock()
        if let t = t, t.isRunning { t.terminate() }
        if let p = p, p.isRunning { p.terminate() }
    }

    func stopSpeaking() {
        lock.lock()
        speechEpoch += 1
        speaking = false
        lock.unlock()
        killExternalTTS()
        DispatchQueue.main.async {
            if self.synth.isSpeaking {
                self.synth.stopSpeaking(at: .immediate)
            }
        }
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        lock.lock()
        speaking = false
        lock.unlock()
    }

    func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        lock.lock()
        speaking = false
        lock.unlock()
    }

    func pollState(_ flags: UnsafeMutablePointer<Int32>?, _ level: UnsafeMutablePointer<Float>?, _ lastMs: UnsafeMutablePointer<Int64>?, _ buf: UnsafeMutablePointer<CChar>?, _ cap: Int) -> Int {
        lock.lock()
        var f: Int32 = 0
        if listening { f |= 1 }
        if speaking { f |= 2 }
        if hasError { f |= 4 }
        let lvl = audioLevel
        let ts = lastSpeechMs
        let out = hasError ? errorText : transcript
        lock.unlock()

        flags?.pointee = f
        level?.pointee = lvl
        lastMs?.pointee = ts
        guard let buf = buf, cap > 0 else { return 0 }
        let utf8 = Array(out.utf8)
        var n = min(utf8.count, cap - 1)
        while n > 0 && n < utf8.count && utf8[n] & 0xc0 == 0x80 { n -= 1 }
        if n > 0 {
            _ = utf8.withUnsafeBytes { ptr in
                memcpy(buf, ptr.baseAddress!, n)
            }
        }
        buf[n] = 0
        return n
    }
}

@_cdecl("vouy_voice_start")
public func vouyVoiceStart(_ language: UnsafePointer<CChar>?) -> Int32 {
    let code = language.map { String(cString: $0) } ?? "en"
    let locales = ["en":"en-US","zh":"zh-CN","ja":"ja-JP","ko":"ko-KR","ar":"ar-SA","es":"es-ES","fr":"fr-FR","de":"de-DE","it":"it-IT","tr":"tr-TR","ru":"ru-RU","hi":"hi-IN","fa":"fa-IR","nl":"nl-NL","pl":"pl-PL","uk":"uk-UA","id":"id-ID","vi":"vi-VN","sv":"sv-SE","ro":"ro-RO"]
    GlideVoiceHost.shared.language = locales[code] ?? code
    return GlideVoiceHost.shared.startListening()
}

@_cdecl("vouy_voice_stop")
public func vouyVoiceStop() {
    GlideVoiceHost.shared.stopListening()
}

@_cdecl("vouy_voice_clear_transcript")
public func vouyVoiceClearTranscript() {
    GlideVoiceHost.shared.clearTranscript()
}

@_cdecl("vouy_voice_speak")
public func vouyVoiceSpeak(_ text: UnsafePointer<CChar>?) {
    guard let text = text else { return }
    GlideVoiceHost.shared.speak(String(cString: text))
}

@_cdecl("vouy_voice_stop_speaking")
public func vouyVoiceStopSpeaking() {
    GlideVoiceHost.shared.stopSpeaking()
}

@_cdecl("vouy_voice_state")
public func vouyVoiceState(_ flags: UnsafeMutablePointer<Int32>?, _ level: UnsafeMutablePointer<Float>?, _ lastMs: UnsafeMutablePointer<Int64>?, _ buf: UnsafeMutablePointer<CChar>?, _ cap: Int) -> Int {
    return GlideVoiceHost.shared.pollState(flags, level, lastMs, buf, cap)
}

private final class PreviewAuditRunner: NSObject, WKNavigationDelegate, WKScriptMessageHandler {
    let webView: WKWebView
    let pngPath: String
    let waitMs: Int
    let width: Int
    let height: Int
    private let sem: DispatchSemaphore
    private var consoleErrors: [String] = []
    private var finished = false
    var resultJSON: String = ""

    init(width: Int, height: Int, waitMs: Int, pngPath: String, sem: DispatchSemaphore) {
        self.width = width
        self.height = height
        self.waitMs = waitMs
        self.pngPath = pngPath
        self.sem = sem

        let cfg = WKWebViewConfiguration()
        let ucc = WKUserContentController()
        let hook = """
        (function(){
          function send(msg){try{window.webkit.messageHandlers.vouyAuditConsole.postMessage(String(msg).slice(0,500));}catch(_){}}
          var origErr = console.error;
          console.error = function(){
            try { send(Array.prototype.slice.call(arguments).map(function(a){try{return typeof a==='object'?JSON.stringify(a):String(a);}catch(_){return String(a);}}).join(' ')); } catch(_) {}
            if (origErr) return origErr.apply(console, arguments);
          };
          window.addEventListener('error', function(e){ send('Error: ' + (e.message||e.type) + (e.filename ? ' ('+e.filename+':'+e.lineno+')' : '')); });
          window.addEventListener('unhandledrejection', function(e){ send('UnhandledRejection: ' + (e.reason && e.reason.message ? e.reason.message : String(e.reason))); });
        })();
        """
        ucc.addUserScript(WKUserScript(source: hook, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        cfg.userContentController = ucc
        self.webView = WKWebView(frame: NSRect(x: 0, y: 0, width: width, height: height), configuration: cfg)
        super.init()
        ucc.add(self, name: "vouyAuditConsole")
        self.webView.navigationDelegate = self
    }

    func start(url: URL) {
        if url.isFileURL {
            webView.loadFileURL(url, allowingReadAccessTo: url.deletingLastPathComponent())
        } else {
            webView.load(URLRequest(url: url))
        }
    }

    func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
        if message.name == "vouyAuditConsole" && consoleErrors.count < 20 {
            consoleErrors.append(String(describing: message.body))
        }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(waitMs)) { [weak self] in
            self?.collectAndSnapshot()
        }
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        let ns = error as NSError
        if ns.domain == NSURLErrorDomain && ns.code == NSURLErrorCancelled { return }
        finishWithError(error.localizedDescription)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        let ns = error as NSError
        if ns.domain == NSURLErrorDomain && ns.code == NSURLErrorCancelled { return }
        finishWithError(error.localizedDescription)
    }

    private func finishWithError(_ msg: String) {
        guard !finished else { return }
        let payload: [String: Any] = [
            "width": width,
            "height": height,
            "error": msg,
            "consoleErrors": consoleErrors,
            "snapshotOk": false,
        ]
        if let data = try? JSONSerialization.data(withJSONObject: payload),
           let s = String(data: data, encoding: .utf8) {
            resultJSON = s
        }
        cleanupAndSignal()
    }

    private func collectAndSnapshot() {
        guard !finished else { return }
        let script = """
        (function(){
          var sw = (document.documentElement && document.documentElement.scrollWidth) ? document.documentElement.scrollWidth : 0;
          var iw = window.innerWidth || 0;
          var sh = (document.documentElement && document.documentElement.scrollHeight) ? document.documentElement.scrollHeight : 0;
          var imgs = Array.prototype.slice.call(document.querySelectorAll('img'));
          var broken = imgs.filter(function(i){ return i.complete && i.naturalWidth === 0; }).map(function(i){ return i.getAttribute('src') || i.alt || '(empty)'; }).slice(0, 10);
          var hs = Array.prototype.slice.call(document.querySelectorAll('h1,h2,h3')).slice(0, 12).map(function(h){ return h.tagName.toLowerCase() + ': ' + (h.innerText || '').trim().slice(0, 80); });
          var fonts = [];
          try {
            if (document.fonts) {
              var seen = {};
              document.fonts.forEach(function(f){ if (f.status === 'loaded' && !seen[f.family]) { seen[f.family] = true; fonts.push(f.family); } });
            }
          } catch(_) {}
          return JSON.stringify({
            url: location.href || '',
            title: document.title || '',
            overflowX: Math.max(0, Math.round(sw - iw)),
            scrollHeight: Math.round(sh),
            brokenImages: broken,
            headings: hs,
            loadedFonts: fonts.slice(0, 12)
          });
        })();
        """
        webView.evaluateJavaScript(script) { [weak self] val, _ in
            guard let self = self, !self.finished else { return }
            var dict: [String: Any] = [:]
            if let s = val as? String,
               let data = s.data(using: .utf8),
               let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
                dict = obj
            }
            dict["width"] = self.width
            dict["height"] = self.height
            dict["consoleErrors"] = self.consoleErrors
            dict["consoleErrorCount"] = self.consoleErrors.count
            self.webView.layoutSubtreeIfNeeded()
            self.webView.takeSnapshot(with: nil) { [weak self] image, _ in
                guard let self = self, !self.finished else { return }
                var snapOk = false
                if let img = image,
                   let tiff = img.tiffRepresentation,
                   let rep = NSBitmapImageRep(data: tiff),
                   let png = rep.representation(using: .png, properties: [:]) {
                    do {
                        try png.write(to: URL(fileURLWithPath: self.pngPath))
                        snapOk = true
                    } catch {}
                }
                dict["snapshotOk"] = snapOk
                if let outData = try? JSONSerialization.data(withJSONObject: dict),
                   let outStr = String(data: outData, encoding: .utf8) {
                    self.resultJSON = outStr
                }
                self.cleanupAndSignal()
            }
        }
    }

    func cleanupAndSignal() {
        guard !finished else { return }
        finished = true
        webView.stopLoading()
        webView.navigationDelegate = nil
        webView.configuration.userContentController.removeScriptMessageHandler(forName: "vouyAuditConsole")
        webView.configuration.userContentController.removeAllUserScripts()
        sem.signal()
    }
}

@_cdecl("vouy_preview_audit_viewport")
public func vouyPreviewAuditViewport(
    _ urlPtr: UnsafePointer<CChar>?,
    _ width: Int32,
    _ height: Int32,
    _ waitMs: Int32,
    _ pngPathPtr: UnsafePointer<CChar>?,
    _ buf: UnsafeMutablePointer<CChar>?,
    _ cap: Int
) -> Int32 {
    if Thread.isMainThread { return 0 }
    guard let urlPtr = urlPtr, let pngPathPtr = pngPathPtr else { return 0 }
    let urlStr = String(cString: urlPtr)
    let pngPath = String(cString: pngPathPtr)
    guard let url = URL(string: urlStr) else { return 0 }

    let w = max(240, min(Int(width), 2560))
    let h = max(240, min(Int(height), 2560))
    let wait = max(100, min(Int(waitMs), 5000))
    let sem = DispatchSemaphore(value: 0)
    var runner: PreviewAuditRunner? = nil

    DispatchQueue.main.async {
        let r = PreviewAuditRunner(width: w, height: h, waitMs: wait, pngPath: pngPath, sem: sem)
        runner = r
        r.start(url: url)
    }

    let waited = sem.wait(timeout: .now() + 8.0)
    if waited == .timedOut {
        DispatchQueue.main.async {
            runner?.cleanupAndSignal()
            runner = nil
        }
        return 0
    }
    let out = runner?.resultJSON ?? ""
    DispatchQueue.main.async {
        runner = nil
    }
    if out.isEmpty { return 0 }
    return Int32(writeUtf8(out, buf, cap))
}
