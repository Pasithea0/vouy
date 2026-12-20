use crate::preview::VoiceState;
use std::{
    io::{BufRead, BufReader, Write},
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{LazyLock, Mutex},
};

const SCRIPT: &str = r#"
$ErrorActionPreference='Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName System.Speech
Add-Type -ReferencedAssemblies ([System.Speech.Recognition.SpeechRecognitionEngine].Assembly.Location) -TypeDefinition @'
using System;
using System.Speech.Recognition;
using System.Threading;
public static class VouySpeech {
 public static void Listen(string code) {
    RecognizerInfo match=null;
    foreach(var r in SpeechRecognitionEngine.InstalledRecognizers()){
      if (String.Equals(r.Culture.Name,code,StringComparison.OrdinalIgnoreCase)){match=r;break;}
      if(match==null && r.Culture.TwoLetterISOLanguageName==code.Split('-')[0])match=r;
    }
    if(match==null){ Console.WriteLine("missing");return; }
    using(var engine=new SpeechRecognitionEngine(match))
    using(var done=new ManualResetEvent(false)){
      engine.LoadGrammar(new DictationGrammar());
      try { engine.SetInputToDefaultAudioDevice(); } catch { Console.WriteLine("nomic"); return; }
      engine.AudioLevelUpdated+=(s,e)=>Console.WriteLine("level "+e.AudioLevel);
      engine.SpeechRecognized+=(s,e)=>Console.WriteLine("text "+e.Result.Text);
      engine.RecognizeCompleted+=(s,e)=>{if(e.Error!=null)Console.WriteLine("error");done.Set();};
      engine.RecognizeAsync(RecognizeMode.Multiple);
      Console.ReadLine();
      engine.RecognizeAsyncStop();
      if(!done.WaitOne(3500))Console.WriteLine("error");
    }
 }
}
'@
[VouySpeech]::Listen($env:VOUY_LANGUAGE)
"#;

#[derive(Default)]
struct Capture {
    child: Option<Child>,
    state: VoiceState,
    generation: u64,
}
static CAPTURE: LazyLock<Mutex<Capture>> = LazyLock::new(Default::default);

pub fn voice_state() -> VoiceState {
    CAPTURE.lock().unwrap().state.clone()
}

pub fn voice_clear_transcript() {
    CAPTURE.lock().unwrap().state = VoiceState::default();
}

pub fn finish_capture() {
    let mut capture = CAPTURE.lock().unwrap();
    if let Some(stdin) = capture.child.as_mut().and_then(|c| c.stdin.as_mut()) {
        let _ = stdin.write_all(b"\n");
    }
}

pub fn voice_stop() {
    let mut capture = CAPTURE.lock().unwrap();
    capture.generation = capture.generation.wrapping_add(1);
    if let Some(mut child) = capture.child.take() {
        let _ = child.kill();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

pub fn voice_start_in(code: &str) -> bool {
    voice_stop();
    let mut child = match Command::new("powershell.exe")
        .creation_flags(0x08000000)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            SCRIPT,
        ])
        .env("VOUY_LANGUAGE", code)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return false,
    };
    let output = BufReader::new(child.stdout.take().unwrap());
    let mut capture = CAPTURE.lock().unwrap();
    capture.child = Some(child);
    capture.state = VoiceState {
        listening: true,
        ..Default::default()
    };
    let generation = capture.generation;
    let separate = !matches!(code, "zh" | "zh-TW" | "ja");
    std::thread::spawn(move || {
        let mut error = None;
        for line in output.lines().map_while(Result::ok) {
            let mut capture = CAPTURE.lock().unwrap();
            if capture.generation != generation {
                return;
            }
            if let Some(level) = line.strip_prefix("level ") {
                capture.state.level = level.parse::<f32>().unwrap_or(0.) / 100.;
            } else if let Some(text) = line.strip_prefix("text ") {
                if separate && !capture.state.text.is_empty() {
                    capture.state.text.push(' ');
                }
                capture.state.text.push_str(text);
            } else if line == "missing" {
                error = Some(
                    "On-device speech recognition unavailable. Install a Windows speech language pack.",
                )
            } else if line == "nomic" {
                error = Some("No microphone detected.");
            } else if line == "error" {
                error = Some("Speech recognition stopped unexpectedly.");
            }
        }
        let mut capture = CAPTURE.lock().unwrap();
        if capture.generation != generation {
            return;
        }
        let Some(mut child) = capture.child.take() else {
            return;
        };
        drop(capture);
        let ok = child.wait().is_ok_and(|status| status.success());
        let mut capture = CAPTURE.lock().unwrap();
        if capture.generation != generation {
            return;
        }
        capture.state.listening = false;
        if !ok || error.is_some() {
            capture.state.has_error = true;
            capture.state.text = error
                .unwrap_or("Check Windows microphone permissions and speech language settings.")
                .into();
        }
    });
    true
}
