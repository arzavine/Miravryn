use windows::Win32::System::Console::{GetConsoleProcessList, SetConsoleTitleW};
use windows::core::w;

/// Sets the native Windows console title.
pub fn set_title() {
    // SAFETY: the literal is NUL-terminated UTF-16.
    let _ = unsafe { SetConsoleTitleW(w!("Miravryn")) };
}

/// Reports whether this process owns the console without another attached process.
pub fn standalone() -> bool {
    let mut processes = [0; 2];
    // SAFETY: GetConsoleProcessList writes at most the number of entries in the buffer.
    unsafe { GetConsoleProcessList(&mut processes) == 1 }
}
