use std::ffi::{CString, c_char, c_int};

unsafe extern "C" {
    #[cfg(windows)]
    fn vouy_entry_env(argc: c_int, argv: *const *const c_char, env: *const *const c_char) -> c_int;
    #[cfg(not(windows))]
    fn vouy_entry(argc: c_int, argv: *const *const c_char) -> c_int;
}

fn called_as_cli(args: &[String]) -> bool {
    args.first().and_then(|a| std::path::Path::new(a).file_stem().map(|s| s.to_string_lossy().to_string())).is_some_and(|s| s == "vouy")
}

pub fn normalize_args(args: Vec<String>) -> Vec<String> {
    if args.len() > 2 && args.get(1).is_some_and(|a| a == "--gui") {
        let mut out = Vec::with_capacity(args.len() - 1);
        out.push(args[0].clone());
        out.extend_from_slice(&args[2..]);
        out
    } else {
        args
    }
}

pub fn is_gui_args(args: &[String]) -> bool {
    if args.len() == 2 && args.get(1).is_some_and(|a| a == "--gui") {
        return true;
    }
    // Windows can supply the installed Vouy.exe name in any case. A bare
    // desktop launch must not enter the CLI just because argv[0] is lowercase.
    if cfg!(windows) && args.len() == 1 {
        return true;
    }
    if called_as_cli(args) {
        return false;
    }
    args.len() <= 1
        || args
            .get(1)
            .is_some_and(|a| a.starts_with("-psn_") || a.starts_with("-NS"))
}

pub fn run_if_requested_with(args: &[String]) {
    if is_gui_args(args) {
        return;
    }
    if let Some(code) = crate::tides::run_if_requested(args) {
        std::process::exit(code);
    }
    let owned: Vec<CString> = args.iter().filter_map(|a| CString::new(a.as_str()).ok()).collect();
    let mut argv: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    #[cfg(windows)]
    let code = {
        let entries: Vec<CString> = std::env::vars_os()
            .filter_map(|(k, v)| CString::new(format!("{}={}", k.to_str()?, v.to_str()?)).ok())
            .collect();
        let mut env: Vec<_> = entries.iter().map(|v| v.as_ptr()).collect();
        env.push(std::ptr::null());
        unsafe { vouy_entry_env(owned.len() as c_int, argv.as_ptr(), env.as_ptr()) }
    };
    #[cfg(not(windows))]
    let code = unsafe { vouy_entry(owned.len() as c_int, argv.as_ptr()) };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::{is_gui_args, normalize_args};

    #[test]
    fn routes_engine_and_internal_subcommands() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(is_gui_args(&s(&["Vouy"])));
        assert!(is_gui_args(&s(&["Vouy", "-psn_0_12345"])));
        assert!(is_gui_args(&s(&["Vouy", "--gui"])));
        assert!(is_gui_args(&s(&["/tmp/.mount_Vouy/usr/bin/vouy", "--gui"])));
        assert!(!is_gui_args(&s(&["Vouy", "--gui", "provider-key", "openai"])));
        assert!(!is_gui_args(&s(&["/tmp/.mount_Vouy/usr/bin/vouy", "--gui", "acp"])));
        assert_eq!(
            normalize_args(s(&["/tmp/.mount_Vouy/usr/bin/vouy", "--gui", "provider-key", "openai"])),
            s(&["/tmp/.mount_Vouy/usr/bin/vouy", "provider-key", "openai"])
        );
        assert_eq!(
            normalize_args(s(&["/tmp/.mount_Vouy/usr/bin/vouy", "--gui"])),
            s(&["/tmp/.mount_Vouy/usr/bin/vouy", "--gui"])
        );
        assert!(!is_gui_args(&s(&["Vouy", "acp"])));
        assert!(!is_gui_args(&s(&["Vouy", "crew", "list"])));
        #[cfg(not(windows))]
        assert!(!is_gui_args(&s(&["/home/me/.local/bin/vouy"])));
        #[cfg(windows)]
        for exe in [r"C:\Program Files\Vouy\vouy.exe", "vouy.exe", "Vouy.exe"] {
            assert!(is_gui_args(&s(&[exe])));
            assert!(!is_gui_args(&s(&[exe, "acp"])));
            assert!(!is_gui_args(&s(&[exe, "--version"])));
        }
        assert!(is_gui_args(&s(&["/Applications/Vouy.app/Contents/MacOS/Vouy"])));
        assert!(is_gui_args(&s(&["/tmp/vouy-app"])));
        assert!(!is_gui_args(&s(&["Vouy", "__vouy_runner__"])));
        assert!(!is_gui_args(&s(&["Vouy", "__vouy_foreground_session__"])));
        assert!(!is_gui_args(&s(&["Vouy", "--vouy-internal-terminal-launcher"])));
        assert!(!is_gui_args(&s(&["Vouy", "--vouy-internal-mcp-owner", "x"])));
        assert!(!is_gui_args(&s(&["Vouy", "--lang", "zh", "acp"])));
    }
}
