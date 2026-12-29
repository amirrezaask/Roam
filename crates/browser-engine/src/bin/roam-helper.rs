use cef::{args::Args, library_loader::LibraryLoader, sandbox::Sandbox};

fn main() {
    let args = Args::new();
    let mut sandbox = Sandbox::new();
    sandbox.initialize(args.as_main_args());
    let loader = LibraryLoader::new(&std::env::current_exe().expect("helper path"), true);
    assert!(loader.load(), "load CEF helper framework");
    cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);
    let status = cef::execute_process(Some(args.as_main_args()), None, std::ptr::null_mut());
    assert_eq!(status, 0, "CEF helper failed");
}
