//! Give extensions a real Chromium tab for each web pane.
use cef::*;

pub(super) fn enabled(extension_profile: bool, setting: Option<&str>) -> bool {
    match setting {
        Some("0") => false,
        Some("1") => true,
        _ => extension_profile,
    }
}

#[test]
fn extension_profiles_get_real_tabs_without_a_launch_flag() {
    assert!(enabled(true, None));
    assert!(!enabled(false, None));
    assert!(!enabled(true, Some("0")));
    assert!(enabled(false, Some("1")));
}

wrap_browser_view_delegate! {
    struct TabDelegate {}
    impl ViewDelegate {}
    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::CHROME }
        fn chrome_toolbar_type(&self, _view: Option<&mut BrowserView>) -> ChromeToolbarType { ChromeToolbarType::NONE }
    }
}
wrap_window_delegate! {
    struct FrameDelegate {}
    impl ViewDelegate {}
    impl PanelDelegate {}
    impl WindowDelegate {
        fn window_runtime_style(&self) -> RuntimeStyle { RuntimeStyle::CHROME }
        fn is_frameless(&self, _window: Option<&mut Window>) -> i32 { 1 }
        fn can_close(&self, _window: Option<&mut Window>) -> i32 { 1 }
        fn initial_bounds(&self, _window: Option<&mut Window>) -> Rect { Rect { x: 0, y: 0, width: 640, height: 480 } }
    }
}

pub(super) fn create(client: &mut Client, context: &mut RequestContext) -> Option<Browser> {
    let mut tab_delegate = TabDelegate::new();
    let view = browser_view_create(
        Some(client),
        Some(&CefString::from("about:blank")),
        Some(&BrowserSettings::default()),
        None,
        Some(context),
        Some(&mut tab_delegate),
    )?;
    let mut frame_delegate = FrameDelegate::new();
    let window = window_create_top_level(Some(&mut frame_delegate))?;
    window.add_child_view(Some(&mut View::from(&view)));
    window.layout();
    view.browser()
}

// The live regression check needs extensions in a disposable, disk-backed profile.
pub(super) fn fixture() -> bool {
    cfg!(debug_assertions)
        && !crate::private_window()
        && std::env::var("ROAM_CHECK_M2").as_deref() == Ok("1")
        && std::env::var("ROAM_CHECK_TABS").as_deref() == Ok("1")
        && std::env::var("ROAM_CHECK_URL").is_ok_and(|s| {
            s.strip_prefix("http://127.0.0.1:")
                .and_then(|tail| tail.strip_suffix('/'))
                .is_some_and(|port| port.parse::<u16>().is_ok())
        })
}
