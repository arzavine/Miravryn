use std::io::{self, IsTerminal, Write};

pub(crate) fn set_title() {
    if !io::stdout().is_terminal() {
        return;
    }
    #[cfg(windows)]
    miravryn_core::host_console::set_title();
    #[cfg(not(windows))]
    {
        print!("\x1b]0;Miravryn\x07");
        let _ = io::stdout().flush();
    }
}

pub(crate) fn pause(mode: Option<&str>, failed: bool) {
    let wait = match mode {
        Some("true") => true,
        Some("if-error") => failed,
        None => failed && standalone_console(),
        _ => false,
    };
    if wait && io::stdin().is_terminal() {
        print!("Press Enter to exit…");
        let _ = io::stdout().flush();
        let _ = io::stdin().read_line(&mut String::new());
    }
}

fn standalone_console() -> bool {
    #[cfg(windows)]
    return miravryn_core::host_console::standalone();
    #[cfg(not(windows))]
    false
}
