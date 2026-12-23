//! Reads Claude Code's `stream-json` output and answers what it asks.
//!
//! The protocol is the one its SDK uses. `fixtures/claude.jsonl` is a recorded
//! run of version 2.1.345, with ids and paths shortened.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

use serde_json::{Value, json};

use super::asks::Ask;
use super::frames;
use super::{Access, Cli, Event, Usage, Words, explain, target, text_of};

/// Bookkeeping of the CLI itself, nothing the user would look for.
const HIDDEN: [&str; 9] = ["ToolSearch", "TodoWrite", "TaskCreate", "TaskUpdate", "TaskList", "TaskGet", "AskUserQuestion", "ExitPlanMode", "EnterPlanMode"];

struct Pending {
    request: String,
    tool: String,
    call: String,
    input: Value,
    suggestions: Value,
    answers: serde_json::Map<String, Value>,
}

impl Pending {
    fn questions(&self) -> &[Value] {
        if self.tool == "AskUserQuestion" { self.input["questions"].as_array().map(Vec::as_slice).unwrap_or(&[]) } else { &[] }
    }

    fn ask(&self) -> Ask {
        if let Some(q) = self.questions().get(self.answers.len()) {
            let options: Vec<Value> = q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| o["label"].as_str().map(|l| (l, o["description"].as_str().unwrap_or(""))))
                .map(|(l, d)| json!({"optionId": l, "name": if d.is_empty() || d == l { l.to_string() } else { format!("{l}: {d}") }, "kind": "allow_once"}))
                .collect();
            return Ask { call: json!({"title": q["question"], "kind": "other", "rawInput": {}}), options: json!(options), question: true };
        }
        if self.tool == "ExitPlanMode" {
            let plan = self.input["plan"].as_str().unwrap_or("");
            return Ask {
                call: json!({"title": format!("{plan}\n\nStart with this plan?"), "kind": "other", "rawInput": {}}),
                options: json!([{"optionId": "allow", "name": "Start", "kind": "allow_once"}, {"optionId": "deny", "name": "Keep planning", "kind": "reject_once"}]),
                question: true,
            };
        }
        let mut options = vec![json!({"optionId": "allow", "name": "Allow", "kind": "allow_once"})];
        if self.suggestions.as_array().is_some_and(|s| !s.is_empty()) {
            options.push(json!({"optionId": "always", "name": "Allow in this chat", "kind": "allow_always"}));
        }
        options.push(json!({"optionId": "deny", "name": "Deny", "kind": "reject_once"}));
        Ask { call: describe(&self.tool, &self.input), options: json!(options), question: false }
    }

    fn respond(&self, response: Value) -> Event {
        Event::Send(json!({"type": "control_response", "response": {"subtype": "success", "request_id": self.request, "response": response}}))
    }
}

/// A call as the engine describes its own: a title, a kind and arguments.
fn describe(name: &str, input: &Value) -> Value {
    let (title, kind) = match name {
        "Read" | "NotebookRead" => ("Read".to_string(), "read"),
        "Edit" | "MultiEdit" | "NotebookEdit" => ("Edit".into(), "edit"),
        "Write" => ("Write".into(), "edit"),
        "Bash" | "PowerShell" => ("Run".into(), "execute"),
        "Glob" | "Grep" | "LS" => ("Search".into(), "search"),
        "WebFetch" => ("Fetch".into(), "fetch"),
        "WebSearch" => ("Web search".into(), "search"),
        "Agent" | "Task" => (format!("Subagent: {}", input["description"].as_str().unwrap_or("task")), "other"),
        "Skill" => ("Skill".into(), "read"),
        _ => match name.strip_prefix("mcp__").and_then(|n| n.split_once("__")) {
            Some((server, tool)) => (format!("{} {}", server.replace('_', " "), tool.replace('_', " ")), "other"),
            None => (name.to_string(), "other"),
        },
    };
    let name = if matches!(name, "Agent" | "Task") { "subagent" } else { name };
    json!({"name": name, "title": title, "kind": kind, "rawInput": frames::small_input(input)})
}

fn diffs(name: &str, input: &Value, before: Option<&str>) -> Vec<Value> {
    let path = input["file_path"].as_str().or_else(|| input["notebook_path"].as_str()).unwrap_or("");
    let pair = |v: &Value| frames::diff(path, v["old_string"].as_str(), v["new_string"].as_str()?);
    match name {
        "Edit" => pair(input).into_iter().collect(),
        "MultiEdit" => input["edits"].as_array().into_iter().flatten().filter_map(pair).collect(),
        "Write" => input["content"].as_str().and_then(|c| frames::diff(path, before, c)).into_iter().collect(),
        _ => vec![],
    }
}

struct Call {
    name: String,
    input: Value,
    begun: Instant,
}

pub struct Reader {
    model: String,
    access: Option<Access>,
    words: Words,
    calls: HashMap<String, Call>,
    todo: Vec<(String, String, String)>,
    /// Subagents it left running. Its answer comes again when they are done.
    background: HashSet<String>,
    follows: bool,
    asks: VecDeque<Pending>,
    /// What the user refused on a card, which needs no second mention.
    refused: HashSet<String>,
    told_model: bool,
    retrying: bool,
    api_error: Option<String>,
}

impl Reader {
    pub fn new(model: &str, access: Option<Access>) -> Self {
        Self {
            model: model.into(),
            access,
            words: Words::default(),
            calls: HashMap::new(),
            todo: vec![],
            background: HashSet::new(),
            follows: false,
            asks: VecDeque::new(),
            refused: HashSet::new(),
            told_model: false,
            retrying: false,
            api_error: None,
        }
    }

    pub fn next_turn(&mut self) {
        self.words = Words::default();
        self.calls.clear();
        self.asks.clear();
        self.refused.clear();
        self.api_error = None;
        self.told_model = false;
        self.follows = false;
    }

    pub fn prompt(&self, content: Vec<Value>) -> Value {
        json!({"type": "user", "message": {"role": "user", "content": content}})
    }

    pub fn usage(&self) -> Option<Usage> {
        self.words.usage()
    }

    pub fn api_error(&mut self) -> Option<String> {
        self.api_error.take()
    }

    pub fn working(&self) -> bool {
        !self.background.is_empty()
    }

    pub fn follows(&self) -> bool {
        self.follows
    }

    pub fn ask(&self) -> Option<Ask> {
        self.asks.front().map(Pending::ask)
    }

    pub fn answered(&mut self, choice: Option<String>) -> Vec<Event> {
        let Some(mut p) = self.asks.pop_front() else { return vec![] };
        let deny = |p: &Pending, why: &str| vec![p.respond(json!({"behavior": "deny", "message": why}))];
        let questions = p.questions().len();
        if questions > 0 {
            let Some(choice) = choice else { return deny(&p, "The user didn't answer. Go on without it, or stop if you can't.") };
            let q = p.questions()[p.answers.len()]["question"].as_str().unwrap_or("").to_string();
            p.answers.insert(q, json!(choice));
            if p.answers.len() < questions {
                self.asks.push_front(p);
                return vec![];
            }
            let mut input = p.input.clone();
            input["answers"] = Value::Object(p.answers.clone());
            return vec![p.respond(json!({"behavior": "allow", "updatedInput": input}))];
        }
        match choice.as_deref() {
            Some("allow") => vec![p.respond(json!({"behavior": "allow", "updatedInput": p.input}))],
            Some("always") => {
                // Never written to the user's own settings.
                let rules: Vec<Value> = p.suggestions.as_array().into_iter().flatten().cloned().map(|mut s| { s["destination"] = json!("session"); s }).collect();
                vec![p.respond(json!({"behavior": "allow", "updatedInput": p.input, "updatedPermissions": rules}))]
            }
            Some("deny") | None => {
                self.refused.insert(p.call.clone());
                deny(&p, "The user said no to this. Don't try it another way.")
            }
            // Typed under a plan.
            Some(words) => {
                self.refused.insert(p.call.clone());
                deny(&p, words)
            }
        }
    }

    fn plan(&self) -> Event {
        let entries: Vec<Value> = self.todo.iter().map(|(_, text, status)| json!({"content": text, "status": status})).collect();
        Event::Step(json!({"sessionUpdate": "plan", "entries": entries}))
    }

    fn call(&mut self, block: &Value, parent: &Value, out: &mut Vec<Event>) {
        let (id, name, input) = (block["id"].as_str().unwrap_or(""), block["name"].as_str().unwrap_or("tool"), &block["input"]);
        if self.calls.contains_key(id) {
            return;
        }
        self.calls.insert(id.into(), Call { name: name.into(), input: input.clone(), begun: Instant::now() });
        // A subagent's own list isn't the task's.
        if name == "TodoWrite" && parent.is_null() {
            self.todo = input["todos"].as_array().into_iter().flatten().filter_map(|t| Some((String::new(), t["content"].as_str()?.into(), t["status"].as_str().unwrap_or("pending").into()))).collect();
            out.push(self.plan());
        }
        if name == "TaskUpdate" && parent.is_null() {
            let task = input["taskId"].as_str().unwrap_or("");
            if input["status"] == "deleted" {
                self.todo.retain(|t| t.0 != task);
            } else if let Some(t) = self.todo.iter_mut().find(|t| t.0 == task) {
                if let Some(s) = input["status"].as_str() { t.2 = s.into(); }
                if let Some(s) = input["subject"].as_str() { t.1 = s.into(); }
            }
            out.push(self.plan());
        }
        if HIDDEN.contains(&name) {
            return;
        }
        let mut u = describe(name, input);
        u["sessionUpdate"] = json!("tool_call");
        u["toolCallId"] = json!(id);
        u["status"] = json!("in_progress");
        u["content"] = json!(diffs(name, input, None));
        u["_meta"] = json!({"vouy": {"parent": parent, "model": input["model"]}});
        out.push(Event::Step(u));
    }

    fn result(&mut self, block: &Value, extra: &Value, parent: &Value, out: &mut Vec<Event>) {
        let id = block["tool_use_id"].as_str().unwrap_or("");
        let Some(call) = self.calls.get(id) else { return };
        let failed = block["is_error"] == true;
        if call.name == "TaskCreate" && !failed && parent.is_null() {
            let task = extra["task"]["id"].as_str().map(str::to_string).unwrap_or_else(|| (self.todo.len() + 1).to_string());
            let text = call.input["subject"].as_str().unwrap_or("").to_string();
            self.todo.push((task, text, "pending".into()));
            out.push(self.plan());
        }
        if HIDDEN.contains(&call.name.as_str()) {
            return;
        }
        let agent = matches!(call.name.as_str(), "Agent" | "Task");
        // The hand-back text wraps the report in notes meant for the model.
        let text = if agent && !failed && extra["content"].is_array() { text_of(&extra["content"]) } else { text_of(&block["content"]) };
        let text = text.strip_prefix("<tool_use_error>").and_then(|t| t.strip_suffix("</tool_use_error>")).unwrap_or(&text).to_string();
        let mut content = vec![frames::text_content(&text)];
        if !failed {
            content.extend(diffs(&call.name, &call.input, extra["originalFile"].as_str()));
        }
        let mut meta = json!({"parent": parent, "ms": extra["totalDurationMs"].as_u64().unwrap_or(call.begun.elapsed().as_millis() as u64)});
        if agent {
            meta["model"] = extra["resolvedModel"].clone();
            meta["tokens"] = extra["totalTokens"].clone();
            meta["tools"] = extra["totalToolUseCount"].clone();
        }
        // Its words for a command that failed.
        let exit = if call.name != "Bash" { None } else if failed { text.strip_prefix("Exit code ").and_then(|t| t.lines().next()?.trim().parse::<i64>().ok()) } else { Some(0) };
        out.push(Event::Step(json!({
            "sessionUpdate": "tool_call_update", "command_result": {"exit_code": exit}, "toolCallId": id, "content": content,
            "status": if failed { "failed" } else { "completed" }, "_meta": {"vouy": meta},
        })));
    }

    pub fn read(&mut self, v: &Value) -> Vec<Event> {
        let mut out = vec![];
        let parent = &v["parent_tool_use_id"];
        match v["type"].as_str().unwrap_or("") {
            "stream_event" if parent.is_null() => {
                let ev = &v["event"];
                match ev["type"].as_str().unwrap_or("") {
                    "message_start" => {
                        self.words.start(ev["message"]["id"].as_str().unwrap_or("message"));
                        if self.words.first.is_none() {
                            self.words.first = usage(&ev["message"]["usage"]);
                        }
                        if std::mem::take(&mut self.retrying) {
                            out.push(recovery("done", ""));
                        }
                    }
                    "content_block_delta" => {
                        let id = self.words.current.clone();
                        self.words.say(&id, ev["delta"]["text"].as_str().unwrap_or(""), &mut out);
                        if let Some(t) = ev["delta"]["thinking"].as_str().filter(|t| !t.is_empty()) {
                            out.push(Event::Note(t.into()));
                        }
                    }
                    _ => {}
                }
            }
            "assistant" => {
                let msg = &v["message"];
                if v["is_api_error_message"] == true || v["error"].is_string() {
                    if parent.is_null() {
                        self.api_error = Some(format!("{} {}", v["error"].as_str().unwrap_or(""), text_of(&msg["content"])));
                    }
                    return out;
                }
                let id = msg["id"].as_str().unwrap_or("message").to_string();
                // With partial messages on, its words already came in as deltas.
                let streamed = self.words.current == id;
                for b in msg["content"].as_array().into_iter().flatten() {
                    match b["type"].as_str().unwrap_or("") {
                        "text" if parent.is_null() && (!streamed || self.words.sent == 0) => self.words.say(&id, b["text"].as_str().unwrap_or(""), &mut out),
                        "thinking" if parent.is_null() && !streamed => out.extend(b["thinking"].as_str().filter(|t| !t.is_empty()).map(|t| Event::Note(t.into()))),
                        "tool_use" | "server_tool_use" => self.call(b, parent, &mut out),
                        _ => {}
                    }
                }
            }
            "user" => {
                for b in v["message"]["content"].as_array().into_iter().flatten() {
                    if b["type"] == "tool_result" {
                        self.result(b, &v["tool_use_result"], parent, &mut out);
                    }
                }
            }
            "control_request" => {
                let r = &v["request"];
                let request = v["request_id"].as_str().unwrap_or("").to_string();
                if r["subtype"] == "can_use_tool" {
                    self.asks.push_back(Pending {
                        request,
                        tool: r["tool_name"].as_str().unwrap_or("").into(),
                        call: r["tool_use_id"].as_str().unwrap_or("").into(),
                        input: r["input"].clone(),
                        suggestions: r["permission_suggestions"].clone(),
                        answers: Default::default(),
                    });
                } else {
                    // Left unanswered, it would wait for good.
                    out.push(Event::Send(json!({"type": "control_response", "response": {"subtype": "error", "request_id": request, "error": "Vouy doesn't support this."}})));
                }
            }
            "control_cancel_request" => {
                let first = self.asks.front().is_some_and(|p| v["request_id"] == p.request);
                self.asks.retain(|p| v["request_id"] != p.request);
                if first {
                    out.push(Event::Withdrawn);
                }
            }
            "system" => self.system(v, &mut out),
            "result" => self.end(v, &mut out),
            _ => {}
        }
        out
    }

    fn system(&mut self, v: &Value, out: &mut Vec<Event>) {
        let task = || v["task_id"].as_str().unwrap_or("").to_string();
        match v["subtype"].as_str().unwrap_or("") {
            "init" if !self.told_model => {
                self.told_model = true;
                out.push(Event::Step(json!({"sessionUpdate": "cli_info", "name": Cli::Claude.label(), "model": v["model"]})));
            }
            "api_retry" => {
                self.retrying = true;
                let why = v["error"].as_str().unwrap_or("no answer").replace('_', " ");
                out.push(recovery("retrying", &format!("Claude Code is trying again ({why}, {} of {})", v["attempt"], v["max_retries"])));
            }
            "compact_boundary" => out.push(notice("info", "Claude Code shortened the earlier conversation to make room.")),
            "task_started" if v["task_type"] == "local_agent" && v["is_backgrounded"] == true => {
                self.background.insert(task());
            }
            "task_notification" => {
                self.follows |= self.background.remove(&task());
            }
            "task_progress" if v["tool_use_id"].is_string() => {
                out.push(Event::Step(json!({"sessionUpdate": "tool_call_update", "toolCallId": v["tool_use_id"], "status": "in_progress",
                    "_meta": {"vouy": {"tokens": v["usage"]["total_tokens"], "tools": v["usage"]["tool_uses"]}}})));
            }
            _ => {}
        }
    }

    fn end(&mut self, v: &Value, out: &mut Vec<Event>) {
        self.follows = false;
        self.words.total = usage(&v["usage"]).or(self.words.total);
        let denied: Vec<String> = v["permission_denials"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| d["tool_name"] != "AskUserQuestion" && !d["tool_use_id"].as_str().is_some_and(|id| self.refused.contains(id)))
            .map(|d| format!("{} {}", d["tool_name"].as_str().unwrap_or("tool"), target(&d["tool_input"])).trim().to_string())
            .collect();
        if !denied.is_empty() {
            let fix = if self.access == Some(Access::Ask) { "" } else { " Allow it in Claude Code's own permission settings." };
            out.push(notice("warning", &format!("Claude Code wasn't allowed to do this: {}.{fix}", super::clip(&denied.join(", "), 400))));
        }
        let errors = v["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" ");
        let answer = v["result"].as_str().unwrap_or("");
        if v["is_error"] == true || v["subtype"].as_str().is_some_and(|s| s.starts_with("error")) {
            let kind = self.api_error.take().unwrap_or_default();
            out.push(Event::Failed(explain(Cli::Claude, &self.model, &kind, if answer.is_empty() { &errors } else { answer })));
        } else {
            let stopped = !self.refused.is_empty();
            self.words.finish(Cli::Claude, &self.model, answer, stopped, out);
        }
    }
}

fn recovery(state: &str, message: &str) -> Event {
    Event::Step(json!({"sessionUpdate": "session_info_update", "_meta": {"vouy": {"modelResponseRecovery": {"state": state, "message": message}}}}))
}

fn notice(severity: &str, title: &str) -> Event {
    Event::Step(json!({"sessionUpdate": "notice", "severity": severity, "title": title}))
}

fn usage(u: &Value) -> Option<Usage> {
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    let cached = n("cache_read_input_tokens");
    let usage = Usage { prompt: n("input_tokens") + n("cache_creation_input_tokens") + cached, cached, output: n("output_tokens") };
    (usage.prompt > 0).then_some(usage)
}
