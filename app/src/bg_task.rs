use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
#[cfg(not(windows))]
use std::process::Command;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

struct BgJob {
    id: String,
    command: String,
    started: Instant,
    child: Mutex<Child>,
    guard: Mutex<Option<crate::lifeline::Guard>>,
    output: Arc<Mutex<String>>,
    done: Arc<AtomicBool>,
    exit_code: Arc<Mutex<Option<i32>>>,
}

static JOBS: OnceLock<Mutex<HashMap<String, Arc<BgJob>>>> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn jobs() -> &'static Mutex<HashMap<String, Arc<BgJob>>> {
    JOBS.get_or_init(Default::default)
}

fn push_output(buf: &Arc<Mutex<String>>, chunk: &str) {
    if let Ok(mut s) = buf.lock() {
        s.push_str(chunk);
        if s.len() > 24_000 {
            let cut = s.len() - 16_000;
            let cut = (cut..s.len()).find(|i| s.is_char_boundary(*i)).unwrap_or(cut);
            s.drain(..cut);
        }
    }
}

fn spawn_reader<R: Read + Send + 'static>(mut r: R, buf: Arc<Mutex<String>>) {
    std::thread::spawn(move || {
        let mut tmp = [0u8; 4096];
        while let Ok(n) = r.read(&mut tmp) {
            if n == 0 {
                break;
            }
            push_output(&buf, &String::from_utf8_lossy(&tmp[..n]));
        }
    });
}

/// Stops a job and everything it started: a dev server under `sh -c` or
/// `cmd /C` outlives its shell otherwise and keeps its port.
fn kill_tree(child: &mut Child) {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return;
    }
    let pid = child.id().to_string();
    #[cfg(unix)]
    let _ = Command::new("kill").args(["-TERM", "--", &format!("-{pid}")]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    #[cfg(windows)]
    let _ = crate::engine::silent_cmd("taskkill").args(["/T", "/F", "/PID", &pid]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let _ = child.kill();
    let _ = child.wait();
}

fn stop(job: &BgJob) {
    if let Ok(mut ch) = job.child.lock() {
        kill_tree(&mut ch);
    }
    job.done.store(true, Ordering::Release);
    job.guard.lock().unwrap().take();
}

/// Stops every running job. The app calls this when it quits.
pub fn stop_all() {
    let running: Vec<_> = jobs().lock().unwrap().values().filter(|job| !poll_job(job).0).cloned().collect();
    running.iter().for_each(|job| stop(job));
}

fn poll_job(job: &BgJob) -> (bool, Option<i32>) {
    if job.done.load(Ordering::Acquire) {
        return (true, *job.exit_code.lock().unwrap());
    }
    if let Ok(mut ch) = job.child.lock()
        && let Ok(Some(st)) = ch.try_wait()
    {
        let code = st.code();
        *job.exit_code.lock().unwrap() = code;
        job.done.store(true, Ordering::Release);
        job.guard.lock().unwrap().take();
        return (true, code);
    }
    (false, None)
}

fn tail(job: &BgJob, max_chars: usize) -> String {
    let s = job.output.lock().unwrap();
    if s.len() <= max_chars {
        s.clone()
    } else {
        let start = s.len() - max_chars;
        let start = (start..s.len()).find(|i| s.is_char_boundary(*i)).unwrap_or(start);
        s[start..].to_string()
    }
}

pub fn run_tool(action: &str, input: &Value, default_cwd: &str) -> String {
    match action {
        "start" => {
            let command = input["command"].as_str().unwrap_or("").trim();
            if command.is_empty() {
                return "Provide a shell command to start in the background.".into();
            }
            let cwd = input["cwd"].as_str().filter(|s| !s.is_empty()).unwrap_or(default_cwd);
            #[cfg(windows)]
            let mut cmd = {
                let mut c = crate::engine::silent_cmd("cmd");
                // `arg` would write `"` as `\"`, which cmd does not understand. With
                // /S it drops the outer quotes and runs the rest as typed.
                std::os::windows::process::CommandExt::raw_arg(&mut c, format!("/D /S /C \"{command}\""));
                c
            };
            #[cfg(not(windows))]
            let mut cmd = {
                let mut c = Command::new("sh");
                c.args(["-c", command]);
                // Its own process group, so `stop` reaches what the shell started.
                #[cfg(unix)]
                std::os::unix::process::CommandExt::process_group(&mut c, 0);
                c
            };
            cmd.current_dir(cwd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => return format!("Could not start background task: {e}"),
            };
            let out = Arc::new(Mutex::new(String::new()));
            if let Some(so) = child.stdout.take() {
                spawn_reader(so, out.clone());
            }
            if let Some(se) = child.stderr.take() {
                spawn_reader(se, out.clone());
            }
            let guard = crate::lifeline::guard(&child);
            let id = format!("bg-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
            let job = Arc::new(BgJob {
                id: id.clone(),
                command: command.to_string(),
                started: Instant::now(),
                child: Mutex::new(child),
                guard: Mutex::new(guard),
                output: out,
                done: Arc::new(AtomicBool::new(false)),
                exit_code: Arc::new(Mutex::new(None)),
            });
            let mut registry=jobs().lock().unwrap();
            let mut finished:Vec<_>=registry.values().filter(|j|poll_job(j).0)
                .map(|j|(j.started,j.id.clone())).collect();
            finished.sort_unstable();
            for (_,old) in finished.iter().take(finished.len().saturating_sub(31)){
                registry.remove(old);
            }
            registry.insert(id.clone(),job.clone());
            drop(registry);
            std::thread::spawn(move || {
                while !poll_job(&job).0 {std::thread::sleep(Duration::from_millis(750));}
            });
            json!({"task_id": id, "status": "running", "command": command}).to_string()
        }
        "status" => {
            let id = input["task_id"].as_str().unwrap_or("");
            let Some(job) = jobs().lock().unwrap().get(id).cloned() else {
                return format!("Unknown background task: {id}");
            };
            let (done, code) = poll_job(&job);
            json!({
                "task_id": job.id,
                "status": if done { "finished" } else { "running" },
                "exit_code": code,
                "elapsed_secs": job.started.elapsed().as_secs(),
                "output": tail(&job, 4000),
            })
            .to_string()
        }
        "wait" => {
            let id = input["task_id"].as_str().unwrap_or("");
            let Some(job) = jobs().lock().unwrap().get(id).cloned() else {
                return format!("Unknown background task: {id}");
            };
            let timeout = input["timeout_secs"].as_u64().unwrap_or(120).clamp(1, 600);
            let deadline = Instant::now() + Duration::from_secs(timeout);
            loop {
                let (done, code) = poll_job(&job);
                if done || Instant::now() >= deadline {
                    return json!({
                        "task_id": job.id,
                        "status": if done { "finished" } else { "running" },
                        "timed_out": !done,
                        "exit_code": code,
                        "elapsed_secs": job.started.elapsed().as_secs(),
                        "output": tail(&job, 6000),
                    })
                    .to_string();
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        }
        "stop" => {
            let id = input["task_id"].as_str().unwrap_or("");
            let Some(job) = jobs().lock().unwrap().get(id).cloned() else {
                return format!("Unknown background task: {id}");
            };
            stop(&job);
            json!({"task_id": job.id, "status": "stopped"}).to_string()
        }
        _ => {
            let list: Vec<Value> = jobs()
                .lock()
                .unwrap()
                .values()
                .map(|job| {
                    let (done, code) = poll_job(job);
                    json!({
                        "task_id": job.id,
                        "command": job.command,
                        "status": if done { "finished" } else { "running" },
                        "exit_code": code,
                        "elapsed_secs": job.started.elapsed().as_secs(),
                    })
                })
                .collect();
            json!({"tasks": list}).to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_and_wait_background_task() {
        let started: Value = serde_json::from_str(&run_tool("start", &json!({"command": "echo bg-ok"}), ".")).unwrap();
        let tid = started["task_id"].as_str().unwrap().to_string();
        let waited: Value = serde_json::from_str(&run_tool("wait", &json!({"task_id": tid, "timeout_secs": 10}), ".")).unwrap();
        assert_eq!(waited["status"], "finished");
        assert_eq!(waited["exit_code"], 0);
        assert!(waited["output"].as_str().unwrap().contains("bg-ok"));
    }

    #[cfg(unix)]
    #[test]
    fn stop_ends_what_the_shell_started() {
        let started: Value = serde_json::from_str(&run_tool("start", &json!({"command": "sleep 47 & sleep 48"}), ".")).unwrap();
        let tid = started["task_id"].as_str().unwrap().to_string();
        let pid = jobs().lock().unwrap().get(&tid).unwrap().child.lock().unwrap().id();
        std::thread::sleep(Duration::from_millis(300));
        let _ = run_tool("stop", &json!({"task_id": tid}), ".");
        std::thread::sleep(Duration::from_millis(300));
        let left = Command::new("pgrep").args(["-g", &pid.to_string()]).output().unwrap();
        assert!(String::from_utf8_lossy(&left.stdout).trim().is_empty());
    }
}
