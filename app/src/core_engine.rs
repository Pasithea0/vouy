use std::ffi::{CString, c_char, c_int};

unsafe extern "C" {
    fn vouy_entry(argc: c_int, argv: *const *const c_char) -> c_int;
}

fn called_as_cli(args: &[String]) -> bool {
    args.first().and_then(|a| std::path::Path::new(a).file_stem().map(|s| s.to_string_lossy().to_string())).is_some_and(|s| s == "vouy")
}

pub fn is_gui_args(args: &[String]) -> bool {
    if args.get(1).is_some_and(|a| a == "--gui") {
        return true;
    }
    if called_as_cli(args) {
        return false;
    }
    args.len() <= 1
        || args
            .get(1)
            .is_some_and(|a| a.starts_with("-psn_") || a.starts_with("-NS") || a == "--gui")
}

pub fn run_if_requested() {
    let args: Vec<String> = std::env::args().collect();
    if is_gui_args(&args) {
        return;
    }
    if let Some(code) = crate::tides::run_if_requested(&args) {
        std::process::exit(code);
    }
    let owned: Vec<CString> = args.into_iter().filter_map(|a| CString::new(a).ok()).collect();
    let mut argv: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
    argv.push(std::ptr::null());
    let code = unsafe { vouy_entry(owned.len() as c_int, argv.as_ptr()) };
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::is_gui_args;

    #[test]
    fn routes_engine_and_internal_subcommands() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(is_gui_args(&s(&["Vouy"])));
        assert!(is_gui_args(&s(&["Vouy", "-psn_0_12345"])));
        assert!(is_gui_args(&s(&["Vouy", "--gui"])));
        assert!(!is_gui_args(&s(&["Vouy", "acp"])));
        assert!(!is_gui_args(&s(&["Vouy", "crew", "list"])));
        assert!(!is_gui_args(&s(&["/home/me/.local/bin/vouy"])));
        assert!(is_gui_args(&s(&["/Applications/Vouy.app/Contents/MacOS/Vouy"])));
        assert!(is_gui_args(&s(&["/tmp/vouy-app"])));
        assert!(!is_gui_args(&s(&["Vouy", "__vouy_runner__"])));
        assert!(!is_gui_args(&s(&["Vouy", "__vouy_foreground_session__"])));
        assert!(!is_gui_args(&s(&["Vouy", "--vouy-internal-terminal-launcher"])));
        assert!(!is_gui_args(&s(&["Vouy", "--vouy-internal-mcp-owner", "x"])));
        assert!(!is_gui_args(&s(&["Vouy", "--lang", "zh", "acp"])));
    }
}
