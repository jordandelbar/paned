//! gpui's run loop for macOS quits by ending the process, which would leave the terminal as it is.

use std::ffi::c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    safe fn CFRunLoopRun();
    safe fn CFRunLoopGetMain() -> *mut c_void;
    fn CFRunLoopStop(run_loop: *mut c_void);
}

/// Has to run on the main thread, as gpui's tasks do.
pub fn run() {
    CFRunLoopRun();
}

pub fn stop() {
    // SAFETY: the main run loop lives as long as the process, and any thread may stop it.
    unsafe { CFRunLoopStop(CFRunLoopGetMain()) }
}
