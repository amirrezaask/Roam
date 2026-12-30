//! The subset of the Ghostty embedding ABI used by the terminal view.
//! Layouts follow GhosttyKit's ghostty.h, including the full action and platform unions.

use std::ffi::{c_char, c_int, c_void};

pub type App = *mut c_void;
pub type Config = *mut c_void;
pub type Surface = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EnvVar {
    pub key: *const c_char,
    pub value: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SurfaceConfig {
    pub platform_tag: u32,
    pub platform: [usize; 5],
    pub userdata: *mut c_void,
    pub scale_factor: f64,
    pub font_size: f32,
    pub working_directory: *const c_char,
    pub command: *const c_char,
    pub env_vars: *mut EnvVar,
    pub env_var_count: usize,
    pub initial_input: *const c_char,
    pub wait_after_command: bool,
    pub context: u32,
    pub io_mode: u32,
    pub io_write_cb: Option<unsafe extern "C" fn(*mut c_void, *const c_char, usize)>,
    pub io_write_userdata: *mut c_void,
    pub renderer_event_cb: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    pub pty_tee_cb: Option<unsafe extern "C" fn(*mut c_void, *const c_char, usize)>,
    pub pty_tee_userdata: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Size {
    pub columns: u16,
    pub rows: u16,
    pub width_px: u32,
    pub height_px: u32,
    pub cell_width_px: u32,
    pub cell_height_px: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Scrollbar {
    pub total: u64,
    pub offset: u64,
    pub len: u64,
    pub revision: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct PromptInput {
    pub length: u32,
    pub caret: u32,
    pub has_selection: bool,
    pub selection_start: u32,
    pub selection_end: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    pub tl_px_x: f64,
    pub tl_px_y: f64,
    pub offset_start: u32,
    pub offset_len: u32,
    pub text: *const c_char,
    pub text_len: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Point {
    pub tag: u32,
    pub coord: u32,
    pub x: u32,
    pub y: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Selection {
    pub top_left: Point,
    pub bottom_right: Point,
    pub rectangle: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Key {
    pub action: u32,
    pub mods: u32,
    pub consumed_mods: u32,
    pub keycode: u32,
    pub text: *const c_char,
    pub unshifted_codepoint: u32,
    pub composing: bool,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Target {
    pub tag: u32,
    pub surface: Surface,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct OpenUrl {
    pub kind: u32,
    pub url: *const c_char,
    pub len: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Finished {
    pub exit_code: i16,
    pub duration: u64,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub union ActionData {
    pub words: [u64; 6],
    pub title: *const c_char,
    pub pwd: *const c_char,
    pub total: isize,
    pub open_url: OpenUrl,
    pub finished: Finished,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Action {
    pub tag: u32,
    pub data: ActionData,
}

#[repr(C)]
pub struct ClipboardContent {
    pub mime: *const c_char,
    pub data: *const c_char,
}
#[repr(C)]
pub struct RuntimeConfig {
    pub userdata: *mut c_void,
    pub supports_selection_clipboard: bool,
    pub wakeup: Option<unsafe extern "C" fn(*mut c_void)>,
    pub action: Option<unsafe extern "C" fn(App, Target, Action) -> bool>,
    pub read: Option<unsafe extern "C" fn(*mut c_void, u32, *mut c_void) -> bool>,
    pub confirm: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void, u32)>,
    pub write: Option<unsafe extern "C" fn(*mut c_void, u32, *const ClipboardContent, usize, bool)>,
    pub close: Option<unsafe extern "C" fn(*mut c_void, bool)>,
    pub tmux: Option<unsafe extern "C" fn(*mut c_void, u32, u32, *const u8, usize)>,
}
#[repr(C)]
pub struct Diagnostic {
    pub message: *const c_char,
}

const _: () = {
    assert!(std::mem::size_of::<SurfaceConfig>() == 168);
    assert!(std::mem::size_of::<RuntimeConfig>() == 72);
    assert!(std::mem::size_of::<Action>() == 56);
    assert!(std::mem::size_of::<Key>() == 32);
};

unsafe extern "C" {
    pub fn ghostty_init(argc: usize, argv: *mut *mut c_char) -> c_int;
    pub fn ghostty_config_new() -> Config;
    pub fn ghostty_config_free(config: Config);
    pub fn ghostty_config_load_string(
        config: Config,
        text: *const c_char,
        len: usize,
        path: *const c_char,
    );
    pub fn ghostty_config_finalize(config: Config);
    pub fn ghostty_config_diagnostics_count(config: Config) -> u32;
    pub fn ghostty_config_get_diagnostic(config: Config, index: u32) -> Diagnostic;
    pub fn ghostty_app_new(config: *const RuntimeConfig, settings: Config) -> App;
    pub fn ghostty_app_free(app: App);
    pub fn ghostty_app_tick(app: App);
    pub fn ghostty_app_set_focus(app: App, focused: bool);
    pub fn ghostty_app_update_config_without_surface_propagation(app: App, config: Config);
    pub fn ghostty_surface_config_new() -> SurfaceConfig;
    pub fn ghostty_surface_new(app: App, config: *const SurfaceConfig) -> Surface;
    pub fn ghostty_surface_free(surface: Surface);
    pub fn ghostty_surface_userdata(surface: Surface) -> *mut c_void;
    pub fn ghostty_surface_set_content_scale(surface: Surface, x: f64, y: f64);
    pub fn ghostty_surface_set_size(surface: Surface, width: u32, height: u32);
    pub fn ghostty_surface_set_display_id(surface: Surface, display: u32);
    pub fn ghostty_surface_set_focus(surface: Surface, focus: bool);
    pub fn ghostty_surface_set_occlusion(surface: Surface, visible: bool);
    pub fn ghostty_surface_refresh(surface: Surface);
    pub fn ghostty_surface_set_render_presented_callback(
        surface: Surface,
        callback: unsafe extern "C" fn(*mut c_void, u64),
        data: *mut c_void,
    ) -> bool;
    pub fn ghostty_surface_request_render_with_token(surface: Surface, token: u64) -> bool;
    pub fn ghostty_surface_complete_clipboard_request(
        surface: Surface,
        text: *const c_char,
        state: *mut c_void,
        confirmed: bool,
    );
    pub fn ghostty_surface_binding_action(
        surface: Surface,
        text: *const c_char,
        len: usize,
    ) -> bool;
    pub fn ghostty_surface_key(surface: Surface, key: Key) -> bool;
    pub fn ghostty_surface_text_input(surface: Surface, text: *const c_char, len: usize);
    pub fn ghostty_surface_preedit(surface: Surface, text: *const c_char, len: usize);
    pub fn ghostty_surface_mouse_pos(surface: Surface, x: f64, y: f64, mods: u32);
    pub fn ghostty_surface_mouse_button(
        surface: Surface,
        state: u32,
        button: u32,
        mods: u32,
    ) -> bool;
    pub fn ghostty_surface_mouse_scroll(surface: Surface, x: f64, y: f64, mods: c_int);
    pub fn ghostty_surface_mouse_captured(surface: Surface) -> bool;
    pub fn ghostty_surface_is_alternate_screen(surface: Surface) -> bool;
    pub fn ghostty_surface_scrollbar(surface: Surface, bar: *mut Scrollbar) -> bool;
    pub fn ghostty_surface_scroll_to_row_pixel_if_revision(
        surface: Surface,
        row: u64,
        pixels: f32,
        revision: u64,
        bar: *mut Scrollbar,
    ) -> bool;
    pub fn ghostty_surface_size(surface: Surface) -> Size;
    pub fn ghostty_surface_has_selection(surface: Surface) -> bool;
    pub fn ghostty_surface_clear_selection(surface: Surface) -> bool;
    pub fn ghostty_surface_quicklook_word(surface: Surface, text: *mut Text) -> bool;
    pub fn ghostty_surface_free_text(surface: Surface, text: *mut Text);
    pub fn ghostty_surface_prompt_input(surface: Surface, input: *mut PromptInput) -> bool;
    pub fn ghostty_surface_select_prompt_input(surface: Surface, start: u32, end: u32) -> bool;
    pub fn ghostty_surface_read_selection(surface: Surface, text: *mut Text) -> bool;
    pub fn ghostty_surface_read_text(surface: Surface, range: Selection, text: *mut Text) -> bool;
    pub fn ghostty_surface_select_screen_rows(surface: Surface, start: u32, end: u32) -> bool;
    pub fn ghostty_surface_ime_point(
        surface: Surface,
        x: *mut f64,
        y: *mut f64,
        w: *mut f64,
        h: *mut f64,
    );
    pub fn ghostty_surface_foreground_pid(surface: Surface) -> u64;
    pub fn ghostty_surface_needs_confirm_quit(surface: Surface) -> bool;
}
