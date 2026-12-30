use std::ffi::{CStr, CString, c_char};
use std::sync::mpsc::{self, Receiver, Sender};

unsafe extern "C" {
    fn roam_organize_tabs(
        titles: *const c_char,
        token: usize,
        finish: extern "C" fn(usize, *const c_char),
    );
}

extern "C" fn finish(token: usize, result: *const c_char) {
    // SAFETY: Swift calls once per request with the original owned sender and
    // a UTF-8 string valid until this callback returns.
    let sender = unsafe { Box::from_raw(token as *mut Sender<String>) };
    // SAFETY: withCString keeps the terminated result alive for this call.
    let text = unsafe { CStr::from_ptr(result) };
    let _ = sender.send(text.to_string_lossy().into_owned());
}

/// Suggest topics asynchronously using Apple's on-device model.
pub fn organize_tabs(titles: &str) -> Receiver<String> {
    let (sender, receiver) = mpsc::channel::<String>();
    if let Ok(input) = CString::new(titles) {
        let token = Box::into_raw(Box::new(sender)) as usize;
        // SAFETY: Swift copies the input synchronously and returns the token to finish.
        unsafe { roam_organize_tabs(input.as_ptr(), token, finish) };
    }
    receiver
}
