import Foundation
import FoundationModels

public typealias VouyFMCallback = @convention(c) (UnsafeMutableRawPointer?, Int32, UnsafePointer<CChar>?) -> Void

private struct Sink: @unchecked Sendable {
    let callback: VouyFMCallback
    let context: UnsafeMutableRawPointer?

    func send(_ kind: Int32, _ text: String) {
        text.withCString { callback(context, kind, $0) }
    }
}

private final class Registry: @unchecked Sendable {
    let lock = NSLock()
    var tasks: [Int64: Task<Void, Never>] = [:]
    var next: Int64 = 1

    func remove(_ id: Int64) {
        lock.lock()
        tasks[id] = nil
        lock.unlock()
    }
}

private let registry = Registry()

private struct Failure: Error {
    let message: String
}

@_cdecl("vouy_fm_available")
public func vouy_fm_available() -> Int32 {
    guard #available(macOS 26.0, *) else { return 4 }
    switch SystemLanguageModel.default.availability {
    case .available:
        return 0
    case .unavailable(let reason):
        switch reason {
        case .appleIntelligenceNotEnabled: return 1
        case .deviceNotEligible: return 2
        case .modelNotReady: return 3
        @unknown default: return 5
        }
    @unknown default:
        return 5
    }
}

@_cdecl("vouy_fm_context_size")
public func vouy_fm_context_size() -> Int32 {
    guard #available(macOS 26.0, *) else { return 0 }
    return Int32(SystemLanguageModel.default.contextSize)
}

@_cdecl("vouy_fm_generate")
public func vouy_fm_generate(_ request: UnsafePointer<CChar>?, _ callback: VouyFMCallback?, _ context: UnsafeMutableRawPointer?) -> Int64 {
    guard let request, let callback else { return 0 }
    let sink = Sink(callback: callback, context: context)
    guard #available(macOS 26.0, *) else {
        sink.send(2, "unavailable|Apple Intelligence needs macOS 26 or later")
        return 0
    }
    let text = String(cString: request)
    guard let object = (try? JSONSerialization.jsonObject(with: Data(text.utf8))) as? [String: Any] else {
        sink.send(2, "bad_request|The request to the on-device model was malformed")
        return 0
    }
    registry.lock.lock()
    let id = registry.next
    registry.next += 1
    let task = Task.detached {
        do {
            try await run(object, sink)
        } catch is CancellationError {
            sink.send(2, "cancelled|The request was cancelled")
        } catch let failure as Failure {
            sink.send(2, "bad_request|" + failure.message)
        } catch {
            sink.send(2, describe(error))
        }
        registry.remove(id)
    }
    registry.tasks[id] = task
    registry.lock.unlock()
    return id
}

@_cdecl("vouy_fm_cancel")
public func vouy_fm_cancel(_ handle: Int64) {
    registry.lock.lock()
    let task = registry.tasks[handle]
    registry.lock.unlock()
    task?.cancel()
}

private func describe(_ error: Error) -> String {
    if #available(macOS 26.0, *), let e = error as? LanguageModelSession.GenerationError {
        switch e {
        case .exceededContextWindowSize:
            return "context_exceeded|The request is larger than the on-device model's context window"
        case .assetsUnavailable:
            return "unavailable|The on-device model assets are not available yet"
        case .guardrailViolation:
            return "guardrail|Apple's on-device safety guardrails blocked this request"
        case .refusal:
            return "refusal|The on-device model refused this request"
        case .unsupportedGuide:
            return "schema|The tool schema uses a constraint the on-device model does not support"
        case .unsupportedLanguageOrLocale:
            return "language|The on-device model does not support this language"
        case .decodingFailure:
            return "decoding|The on-device model produced output that does not match the tool schema"
        case .rateLimited:
            return "rate_limited|The on-device model is rate limited, try again shortly"
        case .concurrentRequests:
            return "busy|The on-device model is busy with another request"
        @unknown default:
            break
        }
    }
    let raw = "\(error)"
    if raw.lowercased().contains("context") && raw.lowercased().contains("exceed") {
        return "context_exceeded|The request is larger than the on-device model's context window"
    }
    let local = error.localizedDescription
    return "generation|" + (local.isEmpty ? raw : local)
}

@available(macOS 26.0, *)
private func run(_ request: [String: Any], _ sink: Sink) async throws {
    let model = SystemLanguageModel.default
    let instructions = request["instructions"] as? String ?? ""
    let prompt = request["prompt"] as? String ?? ""
    let mode = request["mode"] as? String ?? "text"
    var options = GenerationOptions()
    if let t = request["temperature"] as? Double { options.temperature = t }
    if let m = request["max_tokens"] as? Int, m > 0 { options.maximumResponseTokens = m }
    let session = instructions.isEmpty ? LanguageModelSession(model: model) : LanguageModelSession(model: model, instructions: instructions)
    switch mode {
    case "choice":
        let choices = (request["choices"] as? [String]) ?? []
        guard choices.count > 1 else { throw Failure(message: "no choices") }
        let action = DynamicGenerationSchema(name: "Action", anyOf: choices)
        let root = DynamicGenerationSchema(name: "Decision", properties: [DynamicGenerationSchema.Property(name: "action", schema: action)])
        let schema = try GenerationSchema(root: root, dependencies: [])
        let response = try await session.respond(to: prompt, schema: schema, options: options)
        let picked = try response.content.value(String.self, forProperty: "action")
        sink.send(1, picked)
    case "object":
        guard let spec = request["schema"] as? [String: Any] else { throw Failure(message: "no schema") }
        var counter = 0
        let root = convert(spec, name: "Arguments", counter: &counter, top: true)
        let schema = try GenerationSchema(root: root, dependencies: [])
        let response = try await session.respond(to: prompt, schema: schema, options: options)
        sink.send(1, response.content.jsonString)
    default:
        var previous = ""
        for try await snapshot in session.streamResponse(to: prompt, options: options) {
            try Task.checkCancellation()
            let current = snapshot.content
            if current.hasPrefix(previous) {
                let delta = String(current.dropFirst(previous.count))
                if !delta.isEmpty { sink.send(0, delta) }
            } else {
                sink.send(0, current)
            }
            previous = current
        }
        sink.send(1, previous)
    }
}

@available(macOS 26.0, *)
private func convert(_ spec: [String: Any], name: String, counter: inout Int, top: Bool = false) -> DynamicGenerationSchema {
    let description = spec["description"] as? String
    if let values = spec["enum"] as? [Any], !values.isEmpty {
        let strings = values.compactMap { $0 as? String }
        if strings.count == values.count && strings.count > 1 {
            return DynamicGenerationSchema(name: name, description: description, anyOf: strings)
        }
    }
    var type = spec["type"] as? String
    if let list = spec["type"] as? [Any] {
        type = list.compactMap { $0 as? String }.first { $0 != "null" }
    }
    if type == nil && spec["properties"] != nil { type = "object" }
    switch type {
    case "integer":
        return DynamicGenerationSchema(type: Int.self)
    case "number":
        return DynamicGenerationSchema(type: Double.self)
    case "boolean":
        return DynamicGenerationSchema(type: Bool.self)
    case "array":
        let item = (spec["items"] as? [String: Any]) ?? ["type": "string"]
        counter += 1
        return DynamicGenerationSchema(arrayOf: convert(item, name: "Item\(counter)", counter: &counter), minimumElements: nil, maximumElements: nil)
    case "object":
        let required = Set((spec["required"] as? [String]) ?? [])
        let props = (spec["properties"] as? [String: Any]) ?? [:]
        var out: [DynamicGenerationSchema.Property] = []
        for key in props.keys.sorted() {
            guard let child = props[key] as? [String: Any] else { continue }
            counter += 1
            let schema = convert(child, name: "Field\(counter)", counter: &counter)
            out.append(DynamicGenerationSchema.Property(name: key, description: child["description"] as? String, schema: schema, isOptional: !required.contains(key)))
        }
        counter += 1
        return DynamicGenerationSchema(name: top ? name : "Object\(counter)", description: description, properties: out)
    default:
        return DynamicGenerationSchema(type: String.self)
    }
}
