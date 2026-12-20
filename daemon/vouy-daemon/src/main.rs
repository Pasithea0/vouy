mod protocol;

use std::io;
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

use protocol::{
    DaemonState, ProtocolError, RpcFrame, handle_request, read_frame, write_frame,
};

struct CliConfig {
    stdio: bool,
    listen: String,
    space: String,
    sync_root: Option<PathBuf>,
}

fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Option<CliConfig>, String> {
    let mut stdio = false;
    let mut listen = "127.0.0.1:7878".to_string();
    let mut space = "guest".to_string();
    let mut sync_root: Option<PathBuf> = None;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--stdio" => stdio = true,
            "--listen" => {
                listen = iter
                    .next()
                    .ok_or_else(|| "--listen requires an address (e.g. 127.0.0.1:7878)".to_string())?;
            }
            "--space" => {
                space = iter
                    .next()
                    .ok_or_else(|| "--space requires a space name".to_string())?;
            }
            "--sync-root" => {
                let p = iter
                    .next()
                    .ok_or_else(|| "--sync-root requires a directory path".to_string())?;
                sync_root = Some(PathBuf::from(p));
            }
            "-h" | "--help" => {
                println!(
                    "vouy-daemon {} — lightweight guest agent for Vouy Glide\n\n\
                     USAGE:\n  vouy-daemon [--stdio | --listen ADDR] [--space NAME] [--sync-root DIR]",
                    env!("CARGO_PKG_VERSION")
                );
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("vouy-daemon {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    Ok(Some(CliConfig {
        stdio,
        listen,
        space,
        sync_root,
    }))
}

fn serve_stream<R: io::Read, W: io::Write>(
    reader: &mut R,
    writer: &mut W,
    state: &Arc<Mutex<DaemonState>>,
) -> Result<(), ProtocolError> {
    while let Some(frame) = read_frame(reader)? {
        match frame {
            RpcFrame::Request(req) => {
                let outgoing = {
                    let mut guard = state
                        .lock()
                        .map_err(|_| ProtocolError::Io("daemon state mutex poisoned".into()))?;
                    handle_request(&mut guard, &req)
                };
                for out_frame in outgoing {
                    write_frame(writer, &out_frame)?;
                }
            }
            RpcFrame::Response(_) | RpcFrame::Event { .. } => {
                // Guest agent ignores unsolicited responses/events from client.
            }
        }
    }
    Ok(())
}

fn handle_tcp_client(stream: TcpStream, state: Arc<Mutex<DaemonState>>) {
    let mut reader = match stream.try_clone() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("vouy-daemon: clone stream failed: {e}");
            return;
        }
    };
    let mut writer = stream;
    if let Err(e) = serve_stream(&mut reader, &mut writer, &state) {
        eprintln!("vouy-daemon: client closed with error: {e}");
    }
}

fn main() {
    let cfg = match parse_args(std::env::args().skip(1)) {
        Ok(Some(c)) => c,
        Ok(None) => return,
        Err(e) => {
            eprintln!("vouy-daemon: {e}");
            std::process::exit(2);
        }
    };

    let state = Arc::new(Mutex::new(DaemonState::new(cfg.space, cfg.sync_root)));

    if cfg.stdio {
        let stdin = io::stdin();
        let stdout = io::stdout();
        let mut reader = stdin.lock();
        let mut writer = stdout.lock();
        if let Err(e) = serve_stream(&mut reader, &mut writer, &state) {
            eprintln!("vouy-daemon: stdio loop error: {e}");
            std::process::exit(1);
        }
        return;
    }

    let listener = match TcpListener::bind(&cfg.listen) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("vouy-daemon: failed to bind {}: {e}", cfg.listen);
            std::process::exit(1);
        }
    };
    eprintln!("vouy-daemon {} listening on {}", env!("CARGO_PKG_VERSION"), cfg.listen);

    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                let state_clone = Arc::clone(&state);
                thread::spawn(move || handle_tcp_client(stream, state_clone));
            }
            Err(e) => eprintln!("vouy-daemon: accept error: {e}"),
        }
    }
}
