//! The window controller, counterpart of `MainWindow.xaml.cs`: connects the Slint window to the
//! library (background loader, folder navigation, settings, metadata, platform services).
//!
//! Everything here runs on the UI thread. Background work (decoding, folder listing, EXIF,
//! thumbnails, clipboard) runs on other threads and comes back through
//! `slint::invoke_from_event_loop`, tagged with a generation so stale results are dropped.

mod automation;
mod chrome;
mod editing;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use slint::winit_030::{EventResult, WinitWindowAccessor, winit};
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode, VecModel};

use pviewer::app::keymap::{self, Action, Key, KeyContext, KeyInput};
use pviewer::app::loader::{LoadKind, LoadRequest, LoadResult, Loader};
use pviewer::app::view::{self, ViewState};
use pviewer::cli::CliOptions;
use pviewer::config::{self, DefaultZoom, SettingsStore, ThemePreference};
use pviewer::image::cache::DEFAULT_CACHE_BYTES;
use pviewer::image::decoder::{self, DecodeError, DecodeOptions, DecodedImage};
use pviewer::image::jpeg_info::{self, JpegMcuInfo};
use pviewer::image::processor::ImageProcessor;
use pviewer::image::{acrylic, metadata, registry};
use pviewer::logging::describe_file;
use pviewer::navigation::FolderNavigator;
use pviewer::platform::window_chrome::{self, CaptionArea};
use pviewer::platform::windows as win;
use pviewer::text::NumberFormat;

use crate::ui::{AppWindow, FilmItem};

/// Decode box for the launch image, decoded before the window exists (legacy
/// `PreloadLaunchImage`).
const PRELOAD_BOX: (u32, u32) = (1920, 1200);
/// The filmstrip shows the first 50 files of the folder.
const FILMSTRIP_MAX: usize = 50;
/// Decoded filmstrip thumbnails kept for the session.
const THUMB_CACHE_MAX: usize = 300;
/// A drop delivers one event per file; only the first file of a drop is opened.
const DROP_BATCH: Duration = Duration::from_millis(200);
/// The content behind an open flyout must be still this long before the acrylic is blurred
/// again: one refresh takes about 35 ms on the UI thread and would slow down a dragged slider.
const ACRYLIC_SETTLE: Duration = Duration::from_millis(150);
/// Formats the legacy app decoded with WIC: shown from a viewport-sized preview, prefetched,
/// and given 152 px filmstrip thumbnails (others 80 px).
const WIC_FAST: &[&str] = &["jpg", "jpeg", "jpe", "jfif", "png", "bmp", "dib", "ico", "tif", "tiff", "webp", "heic", "heif", "avif", "jxl"];
/// Formats whose legacy histogram was computed from premultiplied WIC pixels.
const PREMULTIPLIED_HISTOGRAM: &[&str] = &["jpg", "jpeg", "jpe", "jfif", "png", "bmp", "dib", "ico", "tif", "tiff"];
/// More menu rows in order (keyboard navigation of the open menu).
const MENU_ITEMS: [&str; 13] = [
    "open", "save-as", "save-lossless", "print", "rename", "copy-to-folder", "open-folder", "wallpaper", "auto-adjust", "grayscale",
    "toggle-slideshow", "batch", "settings",
];

thread_local! {
    static CONTROLLER: RefCell<Option<Rc<Controller>>> = const { RefCell::new(None) };
}

/// Runs `f` with the controller. No-op before start-up and after shutdown.
fn with_controller(f: impl FnOnce(&Rc<Controller>)) {
    let controller = CONTROLLER.with(|c| c.borrow().clone());
    if let Some(c) = controller {
        f(&c);
    }
}

/// Creates the window, runs the event loop and tears everything down when the window closes.
pub fn run(options: CliOptions) -> Result<(), slint::PlatformError> {
    let t0 = Instant::now();
    chrome::select_backend()?;

    let page_index = options.page_index;
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(2, 3);

    type PreloadSlot = Arc<(Mutex<Option<(LoadResult, Delivered)>>, Condvar)>;
    // Slot for generation-1 launch decode so we can attach pixels BEFORE `ui.show()`
    // (eliminates the wasted landing-page frame and double software redraw on startup).
    let preload_slot: PreloadSlot = Arc::new((Mutex::new(None), Condvar::new()));
    let preload_claimed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let slot_cb = preload_slot.clone();
    let claimed_cb = preload_claimed.clone();

    let loader = Loader::new(threads, DEFAULT_CACHE_BYTES, move |result| {
        let delivered = prepare_delivered(&result, page_index);
        if result.request.generation == 1
            && result.request.kind == LoadKind::Show
            && !claimed_cb.load(Ordering::Acquire)
        {
            let (lock, cv) = &*slot_cb;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            if !claimed_cb.load(Ordering::Acquire) {
                *guard = Some((result, delivered));
                cv.notify_one();
                return;
            }
        }
        let _ = slint::invoke_from_event_loop(move || with_controller(|c| c.on_loaded(result, delivered)));
    });

    // Start decoding the launch image AND listing its folder in parallel BEFORE window creation.
    let store = SettingsStore::open_default();
    let launch_file = options.file_path.as_ref().filter(|p| p.is_file()).map(|p| std::path::absolute(p).unwrap_or_else(|_| p.clone()));
    let preload_listing: Option<Arc<Mutex<Option<FolderNavigator>>>> = launch_file.as_ref().map(|path| {
        loader.request(LoadRequest { path: path.clone(), generation: 1, kind: LoadKind::Show, max_size: Some(PRELOAD_BOX) });
        let slot = Arc::new(Mutex::new(None));
        let slot_bg = slot.clone();
        let path_bg = path.clone();
        let (sort, ascending, looping) = (store.current.sort_order, store.current.sort_ascending, store.current.loop_folder_navigation);
        let _ = std::thread::Builder::new().name("pviewer-listing".into()).spawn(move || {
            let mut nav = FolderNavigator::new();
            nav.loop_navigation = looping;
            nav.load_from_file(&path_bg, sort, ascending);
            let mut g = slot_bg.lock().unwrap_or_else(|e| e.into_inner());
            if g.is_none() {
                *g = Some(nav);
                drop(g);
                // If the controller already entered the event loop, deliver asynchronously too.
                let slot_ev = slot_bg.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let nav = slot_ev.lock().unwrap_or_else(|e| e.into_inner()).take();
                    if let Some(nav) = nav {
                        with_controller(|c| c.on_listing(1, nav));
                    }
                });
            }
        });
        slot
    });

    chrome::register_ui_fonts();
    let ui = AppWindow::new()?;
    // WinUI focuses the first control at start-up and draws its keyboard focus visual.
    ui.set_open_focus_visible(true);
    let controller = Rc::new(Controller::new(&ui, loader, options, store));
    CONTROLLER.with(|c| *c.borrow_mut() = Some(controller.clone()));
    wire_callbacks(&ui);
    install_window_event_filter(&ui);
    controller.load_settings_into_ui();
    controller.apply_theme();
    chrome::set_initial_size(&ui);

    // Claim any already-finished launch decode (waiting briefly up to 15 ms so fast PNG/JPG/WebP
    // files are painted on frame #1 with zero landing-page flash).
    let preloaded_ready = if launch_file.is_some() {
        let (lock, cv) = &*preload_slot;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let (mut guard, _) = cv
            .wait_timeout_while(guard, Duration::from_millis(15), |opt| opt.is_none())
            .unwrap_or_else(|e| e.into_inner());
        preload_claimed.store(true, Ordering::Release);
        guard.take()
    } else {
        None
    };

    if let Some(file) = launch_file {
        controller.launch_preloaded(file, preloaded_ready, preload_listing, t0);
    } else {
        controller.launch(None);
    }

    ui.show()?;
    chrome::after_window_created(&ui, controller.caption.clone(), on_system_theme_changed, || {
        with_controller(|c| {
            c.window_ready.set(true);
            c.sync_native_window_theme();
            c.on_viewport_resized();
        })
    });
    drop(controller);

    let result = slint::run_event_loop();

    if let Some(controller) = CONTROLLER.with(|c| c.borrow_mut().take()) {
        controller.shutdown();
    }
    drop(ui);
    result
}

fn on_system_theme_changed() {
    with_controller(|c| c.apply_theme());
}

fn wire_callbacks(ui: &AppWindow) {
    ui.on_action(|id| with_controller(|c| c.on_action(id.as_str())));
    ui.on_key_pressed(|text, ctrl, shift, alt, _repeat| {
        let mut handled = false;
        with_controller(|c| handled = c.on_key(text.as_str(), ctrl, shift, alt));
        handled
    });
    ui.on_viewport_resized(|| with_controller(|c| c.on_viewport_resized()));
    ui.on_popup_opened(|| with_controller(|c| c.refresh_acrylic_soon()));
    ui.on_viewport_wheel(|delta| with_controller(|c| c.on_wheel(delta as f64)));
    ui.on_pan_start(|x, y| with_controller(|c| c.on_pan_start(x as f64, y as f64)));
    ui.on_pan_move(|x, y| with_controller(|c| c.on_pan_move(x as f64, y as f64)));
    ui.on_pan_end(|| with_controller(|c| c.state.borrow_mut().pan = None));
    ui.on_viewport_double_clicked(|| with_controller(|c| c.on_double_click()));
    ui.on_zoom_slider_moved(|value| with_controller(|c| c.on_zoom_slider(value as f64)));
    ui.on_filmstrip_clicked(|item| with_controller(|c| c.on_filmstrip_clicked(item)));
    ui.on_setting_toggled(|name, value| with_controller(|c| c.on_setting_toggled(name.as_str(), value)));
    ui.on_jpeg_quality_changed(|value| with_controller(|c| c.on_jpeg_quality(value)));
    ui.on_theme_selected(|index| with_controller(|c| c.on_theme_selected(index)));
    ui.on_rename_accepted(|name| with_controller(|c| c.on_rename_accepted(name.as_str())));
    ui.on_crop_drag_start(|handle, x, y| with_controller(|c| c.on_crop_drag_start(handle.as_str(), x as f64, y as f64)));
    ui.on_crop_drag_move(|x, y| with_controller(|c| c.on_crop_drag_move(x as f64, y as f64)));
    ui.on_crop_drag_end(|| with_controller(|c| c.on_crop_drag_end()));
    ui.on_crop_aspect_selected(|idx| with_controller(|c| c.set_crop_aspect(idx)));
    ui.on_crop_action(|act| with_controller(|c| c.on_crop_action(act.as_str())));
    ui.on_resize_accepted(|w, h, keep, filt| {
        with_controller(|c| c.on_resize_accepted(w.as_str(), h.as_str(), keep, filt))
    });
    ui.on_batch_pick_output_dir(|| with_controller(|c| c.on_batch_pick_output_dir()));
    ui.on_batch_run(|| with_controller(|c| c.on_batch_run()));
    ui.on_save_prompt_choice(|choice| with_controller(|c| c.on_save_prompt_choice(choice.as_str())));
}

/// Native window events Slint does not turn into callbacks: drops, focus, DPI changes.
fn install_window_event_filter(ui: &AppWindow) {
    ui.window().on_winit_window_event(|_window, event| {
        match event {
            winit::event::WindowEvent::DroppedFile(path) => {
                let path = path.clone();
                with_controller(|c| c.on_dropped_file(path));
            }
            winit::event::WindowEvent::Focused(focused) => {
                let focused = *focused;
                with_controller(|c| c.ui().set_window_active(focused));
            }
            winit::event::WindowEvent::ScaleFactorChanged { .. } => {
                // Re-snap the image to the new pixel grid once Slint has applied the new scale.
                Timer::single_shot(Duration::ZERO, || with_controller(|c| c.on_viewport_resized()));
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

/// What a worker thread prepared for the UI thread along with a decode result.
struct Delivered {
    frame_index: usize,
    pixels: Option<SharedPixelBuffer<Rgba8Pixel>>,
    jpeg: Option<JpegMcuInfo>,
}

/// Loader callback helper (worker thread): copies the frame to show into a Slint pixel buffer
/// and reads the JPEG MCU layout here, off the UI thread.
fn prepare_delivered(result: &LoadResult, page_index: Option<u32>) -> Delivered {
    let mut delivered = Delivered { frame_index: 0, pixels: None, jpeg: None };
    if result.request.kind == LoadKind::Show
        && let Ok(img) = &result.outcome
    {
        delivered.frame_index = initial_frame(img, page_index);
        delivered.pixels = img.frames.get(delivered.frame_index).map(|f| pixel_buffer(&f.image));
        if jpeg_info::is_jpeg_extension(&img.path) {
            delivered.jpeg = jpeg_info::inspect_file(&img.path);
        }
    }
    delivered
}

/// `/page=N` selects page N when the file has that many frames, on every load (legacy).
fn initial_frame(img: &DecodedImage, page_index: Option<u32>) -> usize {
    match page_index {
        Some(page) if page >= 1 && (page as usize) <= img.frames.len() => page as usize - 1,
        _ => 0,
    }
}

fn pixel_buffer(img: &::image::RgbaImage) -> SharedPixelBuffer<Rgba8Pixel> {
    SharedPixelBuffer::clone_from_slice(img.as_raw(), img.width(), img.height())
}

/// Builds a Slint `Image` downscaled to `fit_box` when `img` is larger, avoiding keeping a
/// full-resolution `SharedPixelBuffer` (35+ MB) in Slint while displaying at Fit.
/// Returns `(slint_image, display_max_edge)` along with the scaled `RgbaImage` when resized.
pub(super) fn display_image_for_box(img: &::image::RgbaImage, fit_box: Option<(u32, u32)>) -> (Image, u32, Option<::image::RgbaImage>) {
    let (sw, sh) = img.dimensions();
    if let Some((mw, mh)) = fit_box {
        let mw = mw.max(1);
        let mh = mh.max(1);
        if sw > mw || sh > mh {
            let scale = (mw as f64 / sw as f64).min(mh as f64 / sh as f64);
            let dw = ((sw as f64 * scale).round() as u32).clamp(1, mw);
            let dh = ((sh as f64 * scale).round() as u32).clamp(1, mh);
            let scaled = pviewer::image::processor::resize_rgba(
                img,
                dw,
                dh,
                false,
                pviewer::image::processor::ResampleFilterMode::Bilinear,
            );
            let edge = scaled.width().max(scaled.height());
            let slint_img = Image::from_rgba8(pixel_buffer(&scaled));
            return (slint_img, edge, Some(scaled));
        }
    }
    (Image::from_rgba8(pixel_buffer(img)), sw.max(sh), None)
}

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| list.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Slint key text → keymap key. `None` for keys the viewer does not use (Tab, modifiers, …), so
/// Slint keeps its default handling.
fn parse_key(text: &str) -> Option<Key> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    Some(match c {
        '\u{1b}' => Key::Escape,
        '\n' | '\r' => Key::Enter,
        '\u{8}' => Key::Backspace,
        '\u{7f}' => Key::Delete,
        '\u{F700}' => Key::Up,
        '\u{F701}' => Key::Down,
        '\u{F702}' => Key::Left,
        '\u{F703}' => Key::Right,
        '\u{F705}' => Key::F2,
        '\u{F70E}' => Key::F11,
        '\u{F729}' => Key::Home,
        '\u{F72B}' => Key::End,
        '\u{F72C}' => Key::PageUp,
        '\u{F72D}' => Key::PageDown,
        c if c.is_control() || ('\u{F700}'..='\u{F8FF}').contains(&c) => return None,
        c => Key::char(c),
    })
}

/// A load in progress: shown once the decode arrived, finished once the folder listing (when
/// requested) is in as well.
struct Pending {
    generation: u64,
    path: PathBuf,
    started: Instant,
    shown: bool,
    preview: bool,
}

/// The image on screen.
struct Shown {
    image: Arc<DecodedImage>,
    frame: usize,
    /// Slint images per frame, converted on first display.
    frames: Vec<Option<Image>>,
    jpeg: Option<JpegMcuInfo>,
    full_res_requested: bool,
    /// Longest edge (px) of the `SharedPixelBuffer` currently held by Slint for `frame`.
    display_max_edge: u32,
}

#[derive(Clone, Copy)]
struct Pan {
    start: (f64, f64),
    offsets: (f64, f64),
}

#[derive(Default)]
struct State {
    generation: u64,
    listing_generation: u64,
    pending: Option<Pending>,
    shown: Option<Shown>,
    view: ViewState,
    pan: Option<Pan>,
    full_screen: bool,
    settings_visible: bool,
    info_visible: bool,
    filmstrip_visible: bool,
    /// Folder index of each filmstrip item.
    film_indices: Vec<usize>,
    info_generation: u64,
    last_drop: Option<Instant>,
    slideshow_running: bool,
}

#[derive(Default)]
struct ThumbCache {
    map: HashMap<PathBuf, Image>,
    order: VecDeque<PathBuf>,
}

impl ThumbCache {
    fn get(&self, path: &Path) -> Option<Image> {
        self.map.get(path).cloned()
    }

    fn insert(&mut self, path: PathBuf, image: Image) {
        if self.map.insert(path.clone(), image).is_none() {
            self.order.push_back(path);
        }
        while self.order.len() > THUMB_CACHE_MAX {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

struct Controller {
    ui: slint::Weak<AppWindow>,
    loader: Loader,
    options: CliOptions,
    caption: Arc<CaptionArea>,
    store: RefCell<SettingsStore>,
    nav: RefCell<FolderNavigator>,
    state: RefCell<State>,
    /// `/theme=` until the user picks a theme in Settings.
    forced_theme: RefCell<Option<String>>,
    film_model: Rc<VecModel<FilmItem>>,
    thumbs: RefCell<ThumbCache>,
    film_generation: Arc<AtomicU64>,
    anim_timer: Timer,
    slideshow_timer: Timer,
    /// The native window exists (sizes and scale factor are real).
    window_ready: Cell<bool>,
    launch_done: Cell<bool>,
    /// A flyout acrylic refresh is scheduled for the next turn of the event loop.
    acrylic_pending: Cell<bool>,
    /// Refreshes the acrylic once the content behind an open flyout stops changing.
    acrylic_settle: Timer,
    /// Folder of the last file picked in the Open dialog this session.
    last_open_dir: RefCell<Option<PathBuf>>,
    processor: RefCell<ImageProcessor>,
    crop: RefCell<editing::CropSession>,
    pending_leave: RefCell<Option<editing::PendingLeave>>,
    nf: &'static NumberFormat,
}

impl Controller {
    fn new(ui: &AppWindow, loader: Loader, options: CliOptions, store: SettingsStore) -> Self {
        let film_model = Rc::new(VecModel::default());
        ui.set_filmstrip_items(ModelRc::from(film_model.clone()));
        let mut nav = FolderNavigator::new();
        nav.loop_navigation = store.current.loop_folder_navigation;
        Controller {
            ui: ui.as_weak(),
            loader,
            forced_theme: RefCell::new(options.forced_theme.clone()),
            options,
            caption: Arc::new(CaptionArea::default()),
            store: RefCell::new(store),
            nav: RefCell::new(nav),
            state: RefCell::new(State::default()),
            film_model,
            thumbs: RefCell::new(ThumbCache::default()),
            film_generation: Arc::new(AtomicU64::new(0)),
            anim_timer: Timer::default(),
            slideshow_timer: Timer::default(),
            window_ready: Cell::new(false),
            launch_done: Cell::new(false),
            acrylic_pending: Cell::new(false),
            acrylic_settle: Timer::default(),
            last_open_dir: RefCell::new(None),
            processor: RefCell::new(ImageProcessor::new()),
            crop: RefCell::new(editing::CropSession::default()),
            pending_leave: RefCell::new(None),
            nf: NumberFormat::current(),
        }
    }

    /// The window outlives the controller (see `run`), so this cannot fail while callbacks run.
    fn ui(&self) -> AppWindow {
        self.ui.upgrade().expect("the window outlives the controller")
    }

    fn shutdown(&self) {
        self.anim_timer.stop();
        self.slideshow_timer.stop();
        self.film_generation.fetch_add(1, Ordering::SeqCst);
        self.loader.cancel_all();
    }

    // ------------------------------------------------------------------ launch

    fn launch_preloaded(
        self: &Rc<Self>,
        file: PathBuf,
        ready: Option<(LoadResult, Delivered)>,
        listing_slot: Option<Arc<Mutex<Option<FolderNavigator>>>>,
        started: Instant,
    ) {
        let full = std::path::absolute(&file).unwrap_or(file);
        let initial_nav = listing_slot.and_then(|s| s.lock().unwrap_or_else(|e| e.into_inner()).take());
        if let Some(nav) = initial_nav {
            *self.nav.borrow_mut() = nav;
        }
        {
            let mut st = self.state.borrow_mut();
            st.generation = 1;
            st.listing_generation = 1;
            st.pending = Some(Pending {
                generation: 1,
                path: full,
                started,
                shown: false,
                preview: false,
            });
        }
        if let Some((result, delivered)) = ready {
            self.on_show_result(result, delivered);
        }
    }

    fn sync_native_window_theme(&self) {
        let dark = chrome::resolve_dark(self.forced_theme.borrow().as_deref(), self.store.borrow().current.theme);
        chrome::apply_native_theme(&self.ui(), dark);
    }

    /// Legacy `ApplyLaunchOptions`, first part: open the file or folder from the command line.
    /// The rest runs in [`Controller::continue_launch`] once that load has finished.
    fn launch(self: &Rc<Self>, preloaded: Option<PathBuf>) {
        let Some(path) = self.options.file_path.clone() else {
            self.continue_launch();
            return;
        };
        if path.is_dir() {
            let (sort, ascending) = {
                let s = &self.store.borrow().current;
                (s.sort_order, s.sort_ascending)
            };
            let current = {
                let mut nav = self.nav.borrow_mut();
                nav.load_from_directory(&path, sort, ascending);
                nav.current().map(Path::to_path_buf)
            };
            match current {
                Some(file) => self.load_path(file, false, false),
                None => self.continue_launch(),
            }
        } else if let Some(file) = preloaded {
            self.load_path(file, true, true);
        } else {
            self.continue_launch();
        }
    }

    /// Legacy `ApplyLaunchOptions`, second part (once): thumbnails, full screen, slideshow,
    /// command-line edits, demo state, automation capture.
    fn continue_launch(self: &Rc<Self>) {
        if self.launch_done.replace(true) {
            return;
        }
        let o = &self.options;
        if o.open_thumbnails {
            // The legacy app showed an empty filmstrip here; it is filled like a toggled one.
            self.set_filmstrip_visible(true);
        }
        if o.full_screen {
            self.set_full_screen(true);
        }
        if o.start_slideshow {
            self.start_slideshow();
        }
        self.apply_launch_cli_edits();
        if o.print_and_close {
            tracing::info!("/print is ignored, as in the legacy app.");
        }
        let ui = self.ui();
        match o.demo_state.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("settings") => self.show_settings(true),
            Some("info") => self.set_info_visible(true),
            Some("crop") => self.enter_crop_mode(),
            Some("menu") => ui.invoke_open_more_menu(true),
            Some("zoom") => {
                ui.set_menu_open(false);
                ui.set_open_focus_visible(false);
                ui.set_zoom_slider_focus(true);
                ui.set_zoom_flyout_open(true);
                self.refresh_acrylic_soon();
            }
            _ => {}
        }
        if o.auto_screenshot_path.is_some() || o.auto_dump_uia_path.is_some() || o.exit_after_automation {
            Timer::single_shot(automation::CAPTURE_DELAY, || with_controller(|c| c.run_automation()));
        }
    }

    fn run_automation(self: &Rc<Self>) {
        let ui = self.ui();
        tracing::debug!("Automation capture");
        if let Some(path) = self.options.auto_screenshot_path.clone() {
            ui.set_capture_mode(true);
            let framed = !ui.window().is_maximized() && !self.state.borrow().full_screen;
            if let Err(e) = automation::save_screenshot(&ui, Path::new(&path), framed) {
                tracing::error!("AutoScreenshot capture failed: {e}");
            }
            ui.set_capture_mode(false);
        }
        if self.options.auto_dump_uia_path.is_some() {
            tracing::warn!("AutoDumpUia is not available in this build.");
        }
        if self.options.exit_after_automation {
            Timer::single_shot(automation::EXIT_DELAY, || with_controller(|c| c.close_window()));
        }
    }

    // ------------------------------------------------------------------ loading

    /// Legacy `LoadImageFromPathAsync`. `reset_listing` re-lists the folder (open, drop, rename);
    /// navigation keeps the list. `preloaded`: the decode was already requested at start-up.
    fn load_path(self: &Rc<Self>, path: PathBuf, reset_listing: bool, preloaded: bool) {
        if !preloaded && !self.guard_unsaved(editing::PendingLeave::LoadPath { path: path.clone(), reset_listing }) {
            return;
        }
        self.load_path_unchecked(path, reset_listing, preloaded);
    }

    pub(super) fn load_path_unchecked(self: &Rc<Self>, path: PathBuf, reset_listing: bool, preloaded: bool) {
        self.reset_processor();
        let full = std::path::absolute(&path).unwrap_or(path);
        self.stop_animation();
        let generation = {
            let mut st = self.state.borrow_mut();
            st.generation += 1;
            let generation = st.generation;
            st.pending = Some(Pending {
                generation,
                path: full.clone(),
                started: Instant::now(),
                shown: false,
                preview: false,
            });
            generation
        };
        if reset_listing {
            self.start_listing(generation, full.clone());
        }
        if !preloaded {
            let max_size = Some(self.decode_box());
            self.loader.request(LoadRequest { path: full, generation, kind: LoadKind::Show, max_size });
        }
    }

    /// Display box in physical pixels: the viewport (legacy `GetViewportDecodeSize`).
    fn decode_box(&self) -> (u32, u32) {
        if !self.window_ready.get() {
            return PRELOAD_BOX;
        }
        let ui = self.ui();
        let scale = ui.window().scale_factor() as f64;
        let size = ui.window().size();
        view::decode_box(self.viewport(), (size.width as f64 / scale, size.height as f64 / scale), scale)
    }

    fn start_listing(self: &Rc<Self>, generation: u64, path: PathBuf) {
        self.state.borrow_mut().listing_generation = generation;
        let (sort, ascending, looping) = {
            let s = &self.store.borrow().current;
            (s.sort_order, s.sort_ascending, s.loop_folder_navigation)
        };
        let spawned = std::thread::Builder::new().name("pviewer-listing".into()).spawn(move || {
            let mut nav = FolderNavigator::new();
            nav.loop_navigation = looping;
            nav.load_from_file(&path, sort, ascending);
            let _ = slint::invoke_from_event_loop(move || with_controller(|c| c.on_listing(generation, nav)));
        });
        if let Err(e) = spawned {
            tracing::error!("The folder could not be listed: {e}");
            self.on_listing(generation, FolderNavigator::new());
        }
    }

    fn on_listing(self: &Rc<Self>, generation: u64, nav: FolderNavigator) {
        if self.state.borrow().listing_generation != generation {
            return;
        }
        *self.nav.borrow_mut() = nav;
        if self.state.borrow().shown.is_some() {
            self.update_status();
            self.prefetch_adjacent();
            if self.state.borrow().filmstrip_visible {
                self.populate_filmstrip();
            }
        }
    }

    fn on_loaded(self: &Rc<Self>, result: LoadResult, delivered: Delivered) {
        match result.request.kind {
            LoadKind::Show => self.on_show_result(result, delivered),
            LoadKind::FullResolution => self.on_full_resolution(result),
            LoadKind::Prefetch => {}
        }
    }

    fn on_show_result(self: &Rc<Self>, result: LoadResult, delivered: Delivered) {
        let generation = result.request.generation;
        let wanted = matches!(&self.state.borrow().pending, Some(p) if p.generation == generation && !p.shown);
        if !wanted {
            return;
        }
        let img = match result.outcome {
            Ok(img) => img,
            Err(e) => {
                self.show_load_error(&result.request.path, &e);
                return;
            }
        };
        let ui = self.ui();
        let image = delivered.pixels.map(Image::from_rgba8).unwrap_or_default();
        ui.set_image(image.clone());
        ui.set_image_visible(true);
        ui.set_title_text(view::title_text(Some(&file_name(&img.path))).into());
        let fit = self.store.borrow().current.default_zoom == DefaultZoom::FitToWindow;
        let viewport = self.viewport();
        {
            let mut st = self.state.borrow_mut();
            let mut frames = vec![None; img.frames.len().max(1)];
            let frame = delivered.frame_index.min(frames.len() - 1);
            frames[frame] = Some(image);
            st.view.reset(fit, (img.width, img.height), viewport);
            st.pan = None;
            let is_preview = img.is_preview;
            let display_max_edge = img.frame_max_edge();
            st.shown = Some(Shown {
                image: img,
                frame,
                frames,
                jpeg: delivered.jpeg,
                full_res_requested: false,
                display_max_edge,
            });
            if let Some(p) = st.pending.as_mut() {
                p.shown = true;
                p.preview = is_preview;
            }
        };
        self.apply_view(false);
        self.finish_show();
    }

    /// Error path of the legacy load: the previous image (or the landing page) stays.
    fn show_load_error(self: &Rc<Self>, path: &Path, err: &DecodeError) {
        tracing::error!("Failed to load image: {}: {err}", describe_file(path));
        self.state.borrow_mut().pending = None;
        self.ui().set_status_text(format!("Error loading {}: {err}", file_name(path)).into());
        self.continue_launch();
    }

    /// The rest of a successful load (legacy steps after the folder task): frame pill, status,
    /// prefetch, panes, log line, recent files, animation.
    fn finish_show(self: &Rc<Self>) {
        let Some(pending) = self.state.borrow_mut().pending.take() else { return };
        self.update_frame_pill();
        self.update_status();
        self.prefetch_adjacent();
        let (info, film) = {
            let st = self.state.borrow();
            (st.info_visible, st.filmstrip_visible)
        };
        if info {
            self.update_info_pane();
        }
        if film {
            self.populate_filmstrip();
        }
        tracing::info!(
            "Image shown in {} ms ({}): {}",
            pending.started.elapsed().as_millis(),
            if pending.preview { "preview" } else { "full" },
            describe_file(&pending.path)
        );
        if let Err(e) = self.store.borrow_mut().add_recent_file(&pending.path) {
            tracing::warn!("Recent files could not be saved: {e}");
        }
        self.start_animation();
        self.continue_launch();
    }

    fn on_full_resolution(&self, result: LoadResult) {
        let img = match result.outcome {
            Ok(img) => img,
            Err(e) => {
                tracing::warn!("Full-resolution decode failed: {}: {e}", describe_file(&result.request.path));
                return;
            }
        };
        let image = {
            let mut st = self.state.borrow_mut();
            if st.generation != result.request.generation {
                return;
            }
            let Some(shown) = st.shown.as_mut() else { return };
            if shown.image.path != img.path || img.frames.is_empty() {
                return;
            }
            let frame = shown.frame.min(img.frames.len() - 1);
            let display_max_edge = img.frames[frame].image.width().max(img.frames[frame].image.height());
            let image = Image::from_rgba8(pixel_buffer(&img.frames[frame].image));
            shown.frames = vec![None; img.frames.len()];
            shown.frames[frame] = Some(image.clone());
            shown.frame = frame;
            shown.image = img;
            shown.display_max_edge = display_max_edge;
            image
        };
        self.ui().set_image(image);
        self.apply_view(false);
    }

    /// Legacy `PrefetchAdjacentImages`: next and previous (wrapping) for WIC-fast formats.
    fn prefetch_adjacent(&self) {
        let generation = self.state.borrow().generation;
        let max_size = Some(self.decode_box());
        let nav = self.nav.borrow();
        for index in nav.prefetch_indices() {
            let Some(path) = nav.files().get(index) else { continue };
            if has_extension(path, WIC_FAST) {
                self.loader.request(LoadRequest { path: path.clone(), generation, kind: LoadKind::Prefetch, max_size });
            }
        }
    }

    fn current_path(&self) -> Option<PathBuf> {
        self.state.borrow().shown.as_ref().map(|s| s.image.path.clone())
    }

    fn navigate(self: &Rc<Self>, step: impl FnOnce(&mut FolderNavigator) -> Option<PathBuf>) {
        let next = step(&mut self.nav.borrow_mut());
        if let Some(path) = next {
            self.load_path(path, false, false);
        }
    }

    /// Back to the landing page (after deleting the last image of a folder).
    fn show_landing(&self) {
        self.stop_animation();
        {
            let mut st = self.state.borrow_mut();
            st.shown = None;
            st.pending = None;
            st.pan = None;
        }
        let ui = self.ui();
        ui.set_image(Image::default());
        ui.set_image_visible(false);
        ui.set_frame_pill_visible(false);
        // The legacy app left the window title on the deleted file; both titles are reset here.
        ui.set_title_text(view::title_text(None).into());
        self.reset_info_pane();
        self.update_status();
    }

    // ------------------------------------------------------------------ view

    fn viewport(&self) -> (f64, f64) {
        let ui = self.ui();
        (ui.get_viewport_width() as f64, ui.get_viewport_height() as f64)
    }

    /// Pushes zoom and scroll position to the UI. `explicit`: an explicit zoom, which may ask
    /// for the full-resolution image (legacy `MaybeUpgradeToFullResolution`).
    fn apply_view(&self, explicit: bool) {
        let ui = self.ui();
        let viewport = self.viewport();
        let scale = (ui.window().scale_factor() as f64).max(0.1);
        let box_px = self.decode_box();
        let box_max = box_px.0.max(box_px.1);
        let logical = |px: f64| (px / scale) as f32;
        let mut upgrade = None;
        let mut swap_slint_image: Option<Image> = None;
        let geometry = {
            let mut guard = self.state.borrow_mut();
            let st = &mut *guard;
            let generation = st.generation;
            let Some(shown) = st.shown.as_mut() else { return };
            let dims = (shown.image.width, shown.image.height);
            let max_dim = dims.0.max(dims.1);
            st.view.clamp(dims, viewport);
            let (x, y, w, h) = st.view.image_rect_px(dims, viewport, scale);
            let zoom = st.view.zoom;
            let drawn_max = (max_dim as f64 * zoom * scale).round() as u32;

            if explicit && view::needs_full_resolution(max_dim, shown.display_max_edge, zoom, scale) {
                // First try upgrading directly from full-res RGBA already in memory (edited or decoded).
                let in_mem_full = self
                    .processor
                    .borrow()
                    .current_rgba()
                    .or_else(|| (!shown.image.is_preview).then(|| shown.image.frames.get(shown.frame).map(|f| f.image.clone())).flatten());
                if let Some(full_rgba) = in_mem_full {
                    let (slint_img, edge, _) = display_image_for_box(&full_rgba, None);
                    if let Some(slot) = shown.frames.get_mut(shown.frame) {
                        *slot = Some(slint_img.clone());
                    }
                    shown.display_max_edge = edge;
                    swap_slint_image = Some(slint_img);
                } else if shown.image.is_preview && !shown.full_res_requested {
                    shown.full_res_requested = true;
                    upgrade = Some(LoadRequest { path: shown.image.path.clone(), generation, kind: LoadKind::FullResolution, max_size: None });
                }
            } else if (st.view.fit || drawn_max <= box_max.saturating_add(box_max / 20))
                && shown.display_max_edge > box_max.saturating_add(box_max / 4)
            {
                // Zoomed back out to Fit/viewport size: release oversized full-res Slint buffer (and
                // unedited single-frame full-res RGBA) to reclaim 30+ MB immediately.
                let source_rgba = self
                    .processor
                    .borrow()
                    .current_rgba()
                    .or_else(|| shown.image.frames.get(shown.frame).map(|f| f.image.clone()));
                if let Some(src) = source_rgba {
                    let (slint_img, edge, scaled_rgba) = display_image_for_box(&src, Some(box_px));
                    if let Some(slot) = shown.frames.get_mut(shown.frame) {
                        *slot = Some(slint_img.clone());
                    }
                    shown.display_max_edge = edge;
                    swap_slint_image = Some(slint_img);

                    if !self.processor.borrow().is_modified()
                        && !shown.image.is_preview
                        && shown.image.frames.len() == 1
                        && let Some(preview_rgba) = scaled_rgba
                    {
                        self.processor.borrow_mut().clear();
                        let mut down = (*shown.image).clone();
                        down.is_preview = true;
                        down.frames = vec![pviewer::image::decoder::Frame { image: Arc::new(preview_rgba), delay_ms: 0 }];
                        shown.image = Arc::new(down);
                        shown.full_res_requested = false;
                    }
                }
            }
            (logical(x), logical(y), logical(w), logical(h), view::zoom_text(zoom))
        };
        if let Some(img) = swap_slint_image {
            ui.set_image(img);
        }
        ui.set_image_x(geometry.0);
        ui.set_image_y(geometry.1);
        ui.set_image_w(geometry.2);
        ui.set_image_h(geometry.3);
        ui.set_zoom_text(geometry.4.into());
        if let Some(request) = upgrade {
            self.loader.request(request);
        }
        self.update_status();
        self.refresh_acrylic_when_settled();
    }

    /// Legacy `UpdateStatusBarText`.
    fn update_status(&self) {
        let ui = self.ui();
        let st = self.state.borrow();
        let Some(shown) = &st.shown else {
            ui.set_status_text("".into());
            ui.set_status_visible(false);
            return;
        };
        let nav = self.nav.borrow();
        let position = nav.current_index().map_or(0, |i| i + 1);
        let suffix = shown.jpeg.as_ref().map(JpegMcuInfo::status_suffix).unwrap_or_default();
        let text = view::status_text(position, nav.len(), shown.image.width, shown.image.height, shown.image.file_size, st.view.zoom, &suffix, self.nf);
        ui.set_status_text(text.into());
        ui.set_status_visible(true);
    }

    fn on_viewport_resized(&self) {
        let viewport = self.viewport();
        {
            let mut guard = self.state.borrow_mut();
            let st = &mut *guard;
            if let Some(shown) = &st.shown
                && st.view.fit
            {
                st.view.fit_to((shown.image.width, shown.image.height), viewport);
            }
        }
        self.apply_view(false);
        self.sync_crop_overlay();
        self.refresh_acrylic_soon();
    }

    /// Recomputes the flyout acrylic on the next turn of the event loop when a flyout is open.
    /// Until then the flyouts show the acrylic fallback colour, never a stale surface.
    fn refresh_acrylic_soon(&self) {
        let ui = self.ui();
        if !(ui.get_menu_open() || ui.get_zoom_flyout_open()) {
            return;
        }
        ui.set_acrylic(Image::default());
        if !self.acrylic_pending.replace(true) {
            Timer::single_shot(Duration::ZERO, || with_controller(|c| c.refresh_acrylic()));
        }
    }

    /// The content behind an open flyout changed (zoom, pan, another image): blur it again once
    /// it has been still for [`ACRYLIC_SETTLE`]. The current surface stays until then.
    fn refresh_acrylic_when_settled(&self) {
        let ui = self.ui();
        if ui.get_menu_open() || ui.get_zoom_flyout_open() {
            self.acrylic_settle.start(TimerMode::SingleShot, ACRYLIC_SETTLE, || with_controller(|c| c.refresh_acrylic()));
        }
    }

    /// Snapshots the window with the flyouts hidden and turns it into the acrylic surface
    /// (`image::acrylic`) the flyouts draw through.
    fn refresh_acrylic(&self) {
        self.acrylic_pending.set(false);
        let ui = self.ui();
        if !(ui.get_menu_open() || ui.get_zoom_flyout_open()) {
            return;
        }
        let started = Instant::now();
        ui.set_acrylic_capture(true);
        let snapshot = ui.window().take_snapshot();
        ui.set_acrylic_capture(false);
        let Ok(snapshot) = snapshot else {
            tracing::debug!("Acrylic snapshot failed");
            return;
        };
        let params = acrylic::AcrylicParams::in_app(ui.global::<crate::ui::Theme>().get_dark());
        let scale = ui.window().scale_factor();
        if let Some(surface) = acrylic::in_app_acrylic(snapshot.as_bytes(), snapshot.width(), snapshot.height(), scale, params) {
            let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&surface.pixels, surface.width, surface.height);
            ui.set_acrylic(Image::from_rgba8(buffer));
        }
        tracing::debug!("Acrylic surface in {} ms", started.elapsed().as_millis());
    }

    /// Applies a zoom change to the shown image; `false` when there is none.
    fn zoom_with(&self, change: impl FnOnce(&mut ViewState, (u32, u32), (f64, f64))) -> bool {
        let viewport = self.viewport();
        let explicit = {
            let mut guard = self.state.borrow_mut();
            let st = &mut *guard;
            let Some(shown) = &st.shown else { return false };
            change(&mut st.view, (shown.image.width, shown.image.height), viewport);
            !st.view.fit
        };
        self.apply_view(explicit);
        true
    }

    fn on_wheel(&self, delta: f64) {
        if delta != 0.0 {
            self.zoom_with(|v, img, vp| v.wheel(delta > 0.0, img, vp));
        }
    }

    fn on_double_click(&self) {
        self.zoom_with(|v, img, vp| v.toggle_fit_actual(img, vp));
    }

    fn on_zoom_slider(&self, value: f64) {
        self.zoom_with(|v, img, vp| v.set_zoom(value / 100.0, img, vp));
    }

    fn on_pan_start(&self, x: f64, y: f64) {
        let mut st = self.state.borrow_mut();
        if st.shown.is_some() {
            st.pan = Some(Pan { start: (x, y), offsets: (st.view.offset_x, st.view.offset_y) });
        }
    }

    fn on_pan_move(&self, x: f64, y: f64) {
        let viewport = self.viewport();
        {
            let mut guard = self.state.borrow_mut();
            let st = &mut *guard;
            let (Some(pan), Some(shown)) = (st.pan, &st.shown) else { return };
            let dims = (shown.image.width, shown.image.height);
            st.view.pan_from(pan.offsets, x - pan.start.0, y - pan.start.1, dims, viewport);
        }
        self.apply_view(false);
    }

    // ------------------------------------------------------------------ frames and animation

    fn update_frame_pill(&self) {
        let ui = self.ui();
        let st = self.state.borrow();
        match &st.shown {
            Some(s) if s.image.frames.len() > 1 => {
                ui.set_frame_text(view::frame_label(s.image.is_animated, s.frame, s.image.frames.len()).into());
                ui.set_frame_pill_visible(true);
            }
            _ => ui.set_frame_pill_visible(false),
        }
    }

    /// Shows the frame `delta` steps away (wrapping); returns its display time.
    fn show_frame_offset(&self, delta: isize) -> Option<u32> {
        let (image, delay) = {
            let mut st = self.state.borrow_mut();
            let shown = st.shown.as_mut()?;
            let count = shown.image.frames.len();
            if count <= 1 {
                return None;
            }
            let next = (shown.frame as isize + delta).rem_euclid(count as isize) as usize;
            shown.frame = next;
            let source = &shown.image.frames[next];
            let image = shown.frames[next].get_or_insert_with(|| Image::from_rgba8(pixel_buffer(&source.image))).clone();
            (image, source.delay_ms)
        };
        self.ui().set_image(image);
        self.update_frame_pill();
        Some(delay)
    }

    /// Frame buttons and Alt+PageUp/PageDown stop the animation first (legacy).
    fn step_frame(&self, delta: isize) {
        self.stop_animation();
        self.show_frame_offset(delta);
    }

    fn start_animation(&self) {
        let delay = {
            let st = self.state.borrow();
            match &st.shown {
                Some(s) if s.image.is_animated && s.image.frames.len() > 1 => s.image.frames[s.frame].delay_ms,
                _ => return,
            }
        };
        self.schedule_frame(delay);
    }

    fn schedule_frame(&self, delay_ms: u32) {
        self.anim_timer.start(TimerMode::SingleShot, Duration::from_millis(delay_ms.max(20) as u64), || {
            with_controller(|c| {
                if let Some(delay) = c.show_frame_offset(1) {
                    c.schedule_frame(delay);
                }
            })
        });
    }

    fn stop_animation(&self) {
        self.anim_timer.stop();
    }

    // ------------------------------------------------------------------ input

    fn on_key(self: &Rc<Self>, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        let Some(key) = parse_key(text) else { return false };
        let ui = self.ui();

        // ContentDialog: Enter is the text box's; Esc cancels; nothing reaches the viewer.
        if ui.get_rename_open() {
            if key == Key::Escape {
                ui.set_rename_open(false);
                ui.invoke_restore_focus();
            }
            return true;
        }
        if ui.get_resize_open() {
            if key == Key::Escape {
                ui.set_resize_open(false);
                ui.invoke_restore_focus();
            }
            return true;
        }
        if ui.get_batch_open() {
            if key == Key::Escape {
                ui.set_batch_open(false);
                ui.invoke_restore_focus();
            }
            return true;
        }
        if ui.get_save_prompt_open() {
            if key == Key::Escape {
                ui.set_save_prompt_open(false);
                *self.pending_leave.borrow_mut() = None;
                ui.invoke_restore_focus();
            }
            return true;
        }

        // MenuFlyout keyboard navigation.
        if ui.get_menu_open() {
            let count = MENU_ITEMS.len() as i32;
            let index = ui.get_menu_focus_index();
            match key {
                Key::Escape => {
                    ui.set_menu_open(false);
                    ui.invoke_restore_focus();
                }
                Key::Down => ui.set_menu_focus_index(if index < 0 { 0 } else { (index + 1) % count }),
                Key::Up => ui.set_menu_focus_index(if index < 0 { count - 1 } else { (index + count - 1) % count }),
                Key::Home => ui.set_menu_focus_index(0),
                Key::End => ui.set_menu_focus_index(count - 1),
                Key::Enter | Key::Space if index >= 0 => {
                    ui.set_menu_open(false);
                    ui.invoke_restore_focus();
                    self.on_action(MENU_ITEMS[index as usize]);
                }
                _ => {}
            }
            return true;
        }

        // Zoom flyout: the slider has focus.
        if ui.get_zoom_flyout_open() {
            let value = ui.get_zoom_slider_value() as f64;
            let target = match key {
                Key::Escape => {
                    ui.set_zoom_flyout_open(false);
                    ui.invoke_restore_focus();
                    return true;
                }
                Key::Left | Key::Down => Some(value - view::SLIDER_STEP),
                Key::Right | Key::Up => Some(value + view::SLIDER_STEP),
                Key::Home => Some(view::SLIDER_MIN),
                Key::End => Some(view::SLIDER_MAX),
                _ => None,
            };
            if let Some(target) = target {
                let target = target.clamp(view::SLIDER_MIN, view::SLIDER_MAX);
                ui.set_zoom_slider_focus(true);
                if target != value {
                    ui.set_zoom_slider_value(target as f32);
                    self.on_zoom_slider(target);
                }
            }
            return true;
        }

        // Theme combo box drop-down.
        if ui.get_settings_combo_open() {
            let current = ui.get_settings_combo_keyboard_index();
            let base = if current < 0 { ui.get_setting_theme_index() } else { current };
            match key {
                Key::Escape => {
                    ui.set_settings_combo_open(false);
                    ui.set_settings_combo_keyboard_index(-1);
                }
                Key::Down => ui.set_settings_combo_keyboard_index((base + 1).min(2)),
                Key::Up => ui.set_settings_combo_keyboard_index((base - 1).max(0)),
                Key::Enter | Key::Space => {
                    ui.set_settings_combo_open(false);
                    ui.set_settings_combo_keyboard_index(-1);
                    ui.set_setting_theme_index(base);
                    self.on_theme_selected(base);
                }
                _ => {}
            }
            return true;
        }

        let context = {
            let st = self.state.borrow();
            KeyContext {
                crop_mode: self.crop.borrow().active,
                settings_visible: st.settings_visible,
                full_screen: st.full_screen,
                slideshow_running: st.slideshow_running,
                exit_on_esc: self.options.full_screen_exit_on_esc,
            }
        };
        match keymap::map_key(&KeyInput { key, ctrl, shift, alt }, &context) {
            Some(action) => {
                self.perform(action);
                true
            }
            None => false,
        }
    }

    /// Toolbar, menu, settings and window actions by id.
    fn on_action(self: &Rc<Self>, id: &str) {
        use Action as A;
        // A click moves keyboard focus (and its visual) away from the Open button.
        self.ui().set_open_focus_visible(false);
        let action = match id {
            "settings-back" => Some(A::CloseSettings),
            "open" => Some(A::Open),
            "previous" => Some(A::Previous),
            "next" => Some(A::Next),
            "zoom-out" => Some(A::ZoomOut),
            "zoom-in" => Some(A::ZoomIn),
            "fit" => Some(A::Fit),
            "actual-size" => Some(A::ActualSize),
            "rotate-left" => Some(A::RotateLeft),
            "rotate-right" => Some(A::RotateRight),
            "flip-horizontal" => Some(A::FlipHorizontal),
            "crop" => Some(A::Crop),
            "resize" => Some(A::Resize),
            "undo" => Some(A::Undo),
            "redo" => Some(A::Redo),
            "delete" => Some(A::Delete),
            "toggle-info" => Some(A::ToggleInfo),
            "toggle-thumbnails" => Some(A::ToggleThumbnails),
            "toggle-fullscreen" => Some(A::ToggleFullScreen),
            "save-as" => Some(A::SaveAs),
            "copy" => Some(A::Copy),
            "previous-frame" => Some(A::PrevFrame),
            "next-frame" => Some(A::NextFrame),
            "save-lossless" => Some(A::SaveLossless),
            "print" => Some(A::Print),
            "rename" => Some(A::Rename),
            "auto-adjust" => Some(A::AutoAdjust),
            "grayscale" => Some(A::Grayscale),
            "toggle-slideshow" => Some(A::ToggleSlideshow),
            "batch" => Some(A::Batch),
            _ => None,
        };
        if let Some(action) = action {
            self.perform(action);
            return;
        }
        let ui = self.ui();
        match id {
            "minimize" => ui.window().set_minimized(true),
            "toggle-maximize" => {
                let maximized = ui.window().is_maximized();
                ui.window().set_maximized(!maximized);
            }
            "close" => self.close_window(),
            "share" => self.with_current("Share/Open folder action failed", win::open_containing_folder_and_select),
            "open-folder" => self.with_current("Open containing folder failed", win::open_containing_folder_and_select),
            "wallpaper" => self.with_current("Set as desktop wallpaper failed", win::set_desktop_wallpaper),
            "copy-to-folder" => self.copy_to_folder(),
            "settings" => self.show_settings(true),
            "default-apps" => {
                if let Err(e) = win::open_uri("ms-settings:defaultapps") {
                    tracing::error!("Default apps settings could not be opened: {e}");
                }
            }
            "open-github" => {
                if let Err(e) = win::open_uri("https://github.com/pamgarfield") {
                    tracing::error!("GitHub link could not be opened: {e}");
                }
            }
            "clear-recent" => match self.store.borrow_mut().clear_recent_files() {
                Ok(()) => tracing::info!("Recent files cleared."),
                Err(e) => tracing::error!("Recent files could not be cleared: {e}"),
            },
            "clear-logs-cache" => {
                self.loader.clear_cache();
                self.thumbs.borrow_mut().clear();
                // Today's log too: the line below then starts a new one.
                pviewer::logging::release_log_file();
                match config::clear_logs_and_cache() {
                    Ok(count) => tracing::info!("Logs and cache cleared ({count} files deleted)."),
                    Err(e) => tracing::error!("Logs and cache could not be cleared: {e}"),
                }
            }
            other => tracing::debug!("Unhandled action {other}"),
        }
    }

    fn perform(self: &Rc<Self>, action: Action) {
        use Action as A;
        match action {
            A::Open => self.open_dialog(),
            A::Copy => self.copy_image(),
            A::Fit => {
                self.zoom_with(|v, img, vp| v.fit_to(img, vp));
            }
            A::ActualSize => {
                self.zoom_with(|v, img, vp| v.set_zoom(1.0, img, vp));
            }
            A::ZoomIn => {
                self.zoom_with(|v, img, vp| v.set_zoom(v.zoom * view::ZOOM_BUTTON_STEP, img, vp));
            }
            A::ZoomOut => {
                self.zoom_with(|v, img, vp| v.set_zoom(v.zoom / view::ZOOM_BUTTON_STEP, img, vp));
            }
            A::Next => self.navigate(FolderNavigator::move_next),
            A::Previous => self.navigate(FolderNavigator::move_previous),
            A::First => self.navigate(FolderNavigator::move_first),
            A::Last => self.navigate(FolderNavigator::move_last),
            A::NextFrame => self.step_frame(1),
            A::PrevFrame => self.step_frame(-1),
            A::Delete => self.delete_current(),
            A::Rename => self.open_rename(),
            A::ToggleInfo => {
                let visible = !self.state.borrow().info_visible;
                self.set_info_visible(visible);
            }
            A::ToggleThumbnails => {
                let visible = !self.state.borrow().filmstrip_visible;
                self.set_filmstrip_visible(visible);
            }
            A::ToggleSlideshow => {
                if self.state.borrow().slideshow_running {
                    self.stop_slideshow();
                } else {
                    self.start_slideshow();
                }
            }
            A::StopSlideshow => self.stop_slideshow(),
            A::Print => self.with_current("Print launch failed", win::print_with_paint),
            A::ToggleFullScreen => {
                let on = !self.state.borrow().full_screen;
                self.set_full_screen(on);
            }
            A::ExitFullScreen => self.set_full_screen(false),
            A::CloseWindow => self.close_window(),
            A::CloseSettings => self.show_settings(false),
            A::Undo => self.edit_undo(),
            A::Redo => self.edit_redo(),
            A::SaveAs => self.save_as_dialog(),
            A::SaveLossless => self.save_lossless_dialog(),
            A::Crop => self.toggle_crop_mode(),
            A::RotateLeft => self.run_edit("Rotated left", ImageProcessor::rotate_left),
            A::RotateRight => self.run_edit("Rotated right", ImageProcessor::rotate_right),
            A::FlipHorizontal => self.run_edit("Flipped horizontally", ImageProcessor::flip_horizontal),
            A::FlipVertical => self.run_edit("Flipped vertically", ImageProcessor::flip_vertical),
            A::Resize => self.open_resize_dialog(),
            A::Grayscale => self.run_edit("Converted to grayscale", ImageProcessor::convert_to_grayscale),
            A::AutoAdjust => self.run_edit("Auto-adjusted colors", ImageProcessor::auto_adjust),
            A::Batch => self.open_batch_dialog(),
            A::ApplyCrop => self.apply_crop(),
            A::CancelCrop => self.exit_crop_mode(),
            A::NudgeCrop { arrow, ctrl, shift } => self.nudge_crop(arrow, ctrl || shift),
            A::ToggleMcuSnap => self.toggle_crop_mcu_snap(),
            A::SwapCropAspect => self.swap_crop_aspect(),
            A::ResetCrop => self.reset_crop(),
        }
    }

    fn on_dropped_file(self: &Rc<Self>, path: PathBuf) {
        let now = Instant::now();
        {
            let mut st = self.state.borrow_mut();
            let same_drop = st.last_drop.is_some_and(|t| now.duration_since(t) < DROP_BATCH);
            st.last_drop = Some(now);
            if same_drop {
                return;
            }
        }
        if path.is_file() && registry::is_supported_path(&path) {
            self.show_settings(false);
            self.load_path(path, true, false);
        }
    }

    fn on_filmstrip_clicked(self: &Rc<Self>, item: i32) {
        let index = usize::try_from(item).ok().and_then(|i| self.state.borrow().film_indices.get(i).copied());
        if let Some(index) = index {
            self.navigate(|nav| nav.move_to_index(index));
        }
    }

    // ------------------------------------------------------------------ file actions

    /// Runs a shell action on the shown file and logs a failure.
    fn with_current(&self, failure: &str, action: fn(&Path) -> std::io::Result<()>) {
        let Some(path) = self.current_path() else { return };
        if let Err(e) = action(&path) {
            tracing::error!("{failure}: {}: {e}", describe_file(&path));
        }
    }

    /// Gives a file dialog the window as owner (modal, centred on it).
    fn parented(&self, dialog: rfd::AsyncFileDialog) -> rfd::AsyncFileDialog {
        let mut slot = Some(dialog);
        let parented = self.ui().window().with_winit_window(|w| slot.take().map(|d| d.set_parent(w))).flatten();
        parented.or(slot).expect("the dialog is in one of the two places")
    }

    /// Open dialog: starts in Pictures (then in the last folder used), all supported types.
    fn open_dialog(&self) {
        let start = self.last_open_dir.borrow().clone().or_else(window_chrome::pictures_dir);
        let mut dialog = rfd::AsyncFileDialog::new();
        if let Some(dir) = start {
            dialog = dialog.set_directory(dir);
        }
        for (name, extensions) in registry::open_dialog_filters() {
            dialog = dialog.add_filter(name, &extensions);
        }
        let dialog = self.parented(dialog);
        let spawned = slint::spawn_local(async move {
            let Some(file) = dialog.pick_file().await else { return };
            let path = file.path().to_path_buf();
            with_controller(|c| {
                *c.last_open_dir.borrow_mut() = path.parent().map(Path::to_path_buf);
                c.show_settings(false);
                c.load_path(path, true, false);
            });
        });
        if let Err(e) = spawned {
            tracing::error!("The Open dialog could not be shown: {e}");
        }
    }

    fn copy_to_folder(&self) {
        let Some(path) = self.current_path() else { return };
        let dialog = self.parented(rfd::AsyncFileDialog::new());
        let spawned = slint::spawn_local(async move {
            let Some(dir) = dialog.pick_folder().await else { return };
            if let Err(e) = pviewer::fileops::copy_to_folder(&path, dir.path(), true) {
                tracing::error!("Copy to folder failed: {}: {e}", describe_file(&path));
            }
        });
        if let Err(e) = spawned {
            tracing::error!("The folder picker could not be shown: {e}");
        }
    }

    /// Copies the full-resolution image (first frame) to the clipboard on a background thread.
    fn copy_image(&self) {
        let Some(path) = self.current_path() else { return };
        let spawned = std::thread::Builder::new().name("pviewer-clipboard".into()).spawn(move || {
            let result = (|| -> Result<(), String> {
                let options = DecodeOptions { max_frames: 1, ..Default::default() };
                let decoded = decoder::decode_file(&path, &options).map_err(|e| e.to_string())?;
                let frame = decoded.frames.first().ok_or("The image has no frames.")?;
                win::copy_image_to_clipboard(&frame.image).map_err(|e| e.to_string())
            })();
            let _ = slint::invoke_from_event_loop(move || match result {
                Ok(()) => with_controller(|c| c.ui().set_status_text("Image copied to clipboard".into())),
                Err(e) => tracing::error!("Failed to copy image to clipboard: {e}"),
            });
        });
        if let Err(e) = spawned {
            tracing::error!("Failed to copy image to clipboard: {e}");
        }
    }

    /// Delete key: to the Recycle Bin without confirmation, then the next image (legacy).
    fn delete_current(self: &Rc<Self>) {
        let Some(path) = self.current_path() else { return };
        if let Err(e) = win::delete_to_recycle_bin(&path) {
            tracing::error!("Delete failed: {}: {e}", describe_file(&path));
            return;
        }
        let next = self.nav.borrow_mut().remove_current_and_advance();
        match next {
            Some(next) => self.load_path(next, false, false),
            None => self.show_landing(),
        }
        self.update_status();
    }

    fn open_rename(&self) {
        let Some(path) = self.current_path() else { return };
        let ui = self.ui();
        ui.set_menu_open(false);
        ui.set_zoom_flyout_open(false);
        ui.set_rename_text(file_name(&path).into());
        ui.set_rename_open(true);
    }

    fn on_rename_accepted(self: &Rc<Self>, text: &str) {
        let name = text.trim();
        if name.is_empty() {
            return;
        }
        let Some(path) = self.current_path() else { return };
        match pviewer::fileops::rename_file(&path, name) {
            Ok(renamed) => self.load_path(renamed, true, false),
            Err(e) => tracing::error!("Rename failed: {}: {e}", describe_file(&path)),
        }
    }

    fn close_window(&self) {
        if !self.guard_unsaved(editing::PendingLeave::Close) {
            return;
        }
        if let Err(e) = self.ui().hide() {
            tracing::error!("The window could not be closed: {e}");
        }
    }

    // ------------------------------------------------------------------ panes and modes

    fn show_settings(&self, show: bool) {
        let ui = self.ui();
        self.state.borrow_mut().settings_visible = show;
        self.caption.back_button.store(show, Ordering::Relaxed);
        if show {
            ui.set_open_focus_visible(false); // the Open button is hidden with the toolbar
        }
        ui.set_menu_open(false);
        ui.set_zoom_flyout_open(false);
        if !show {
            ui.set_settings_combo_open(false);
            ui.set_settings_combo_keyboard_index(-1);
        }
        ui.set_show_settings(show);
        ui.invoke_restore_focus();
    }

    fn set_full_screen(&self, on: bool) {
        {
            let mut st = self.state.borrow_mut();
            if st.full_screen == on {
                return;
            }
            st.full_screen = on;
        }
        let ui = self.ui();
        self.caption.enabled.store(!on, Ordering::Relaxed);
        ui.set_fullscreen_mode(on);
        chrome::set_full_screen(&ui, on);
    }

    fn start_slideshow(&self) {
        let seconds = self.store.borrow().current.slideshow_interval_seconds.max(1.0);
        self.slideshow_timer.start(TimerMode::Repeated, Duration::from_secs_f64(seconds), || {
            with_controller(|c| c.navigate(FolderNavigator::move_next))
        });
        self.state.borrow_mut().slideshow_running = true;
        self.ui().set_slideshow_running(true);
    }

    fn stop_slideshow(&self) {
        self.slideshow_timer.stop();
        self.state.borrow_mut().slideshow_running = false;
        self.ui().set_slideshow_running(false);
    }

    fn set_info_visible(&self, visible: bool) {
        self.state.borrow_mut().info_visible = visible;
        self.ui().set_info_visible(visible);
        if visible {
            self.update_info_pane();
        }
    }

    fn reset_info_pane(&self) {
        self.state.borrow_mut().info_generation += 1;
        let ui = self.ui();
        for set in [AppWindow::set_info_file_name, AppWindow::set_info_dimensions, AppWindow::set_info_size, AppWindow::set_info_format] {
            set(&ui, "-".into());
        }
        ui.set_info_camera("".into());
        ui.set_info_exif("".into());
        ui.set_histogram_commands("".into());
    }

    /// Legacy `UpdateInfoPane`: EXIF and histogram are computed on a background thread.
    fn update_info_pane(&self) {
        let (image, pixels, generation) = {
            let mut st = self.state.borrow_mut();
            if !st.info_visible {
                return;
            }
            let Some(shown) = &st.shown else { return };
            let image = shown.image.clone();
            let pixels = image.frames.get(shown.frame).map(|f| f.image.clone());
            st.info_generation += 1;
            (image, pixels, st.info_generation)
        };
        let nf = self.nf;
        let spawned = std::thread::Builder::new().name("pviewer-info".into()).spawn(move || {
            let exif = metadata::read_exif_with(&image.path, nf);
            let lines = metadata::info_lines(&image, (image.width, image.height), &exif, nf);
            let histogram = pixels
                .map(|p| {
                    let premultiplied = has_extension(&image.path, PREMULTIPLIED_HISTOGRAM);
                    let h = metadata::histogram_from_rgba(p.as_raw(), p.width(), p.height(), premultiplied);
                    metadata::histogram_path(&h, 256.0, 96.0)
                })
                .unwrap_or_default();
            let _ = slint::invoke_from_event_loop(move || with_controller(|c| c.apply_info(generation, lines, histogram)));
        });
        if let Err(e) = spawned {
            tracing::error!("Image info could not be computed: {e}");
        }
    }

    fn apply_info(&self, generation: u64, lines: metadata::InfoLines, histogram: String) {
        if self.state.borrow().info_generation != generation {
            return;
        }
        let ui = self.ui();
        ui.set_info_file_name(lines.file_name.into());
        ui.set_info_dimensions(lines.dimensions.into());
        ui.set_info_size(lines.size.into());
        ui.set_info_format(lines.format.into());
        ui.set_info_camera(lines.camera.into());
        ui.set_info_exif(lines.exif.into());
        ui.set_histogram_commands(histogram.into());
    }

    fn set_filmstrip_visible(&self, visible: bool) {
        self.state.borrow_mut().filmstrip_visible = visible;
        self.ui().set_filmstrip_visible(visible);
        if visible {
            self.populate_filmstrip();
        }
    }

    /// Legacy `PopulateFilmstripAsync`: the first 50 files in order, unreadable ones skipped.
    fn populate_filmstrip(&self) {
        let generation = self.film_generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.film_model.set_vec(Vec::new());
        self.state.borrow_mut().film_indices.clear();
        let jobs: Vec<(usize, PathBuf, bool)> = {
            let thumbs = self.thumbs.borrow();
            self.nav.borrow().files().iter().take(FILMSTRIP_MAX).enumerate().map(|(i, p)| (i, p.clone(), thumbs.map.contains_key(p))).collect()
        };
        let current = self.film_generation.clone();
        let spawned = std::thread::Builder::new().name("pviewer-filmstrip".into()).spawn(move || {
            for (index, path, cached) in jobs {
                if current.load(Ordering::SeqCst) != generation {
                    return;
                }
                let pixels = if cached {
                    None
                } else {
                    let edge = if has_extension(&path, WIC_FAST) { 152 } else { 80 };
                    match decoder::decode_thumbnail(&path, edge) {
                        Ok(thumb) => Some(pixel_buffer(&thumb)),
                        Err(_) => continue,
                    }
                };
                let _ = slint::invoke_from_event_loop(move || with_controller(|c| c.add_thumbnail(generation, index, path, pixels)));
            }
        });
        if let Err(e) = spawned {
            tracing::error!("Thumbnails could not be created: {e}");
        }
    }

    fn add_thumbnail(&self, generation: u64, index: usize, path: PathBuf, pixels: Option<SharedPixelBuffer<Rgba8Pixel>>) {
        if self.film_generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let thumb = match pixels {
            Some(pixels) => {
                let image = Image::from_rgba8(pixels);
                self.thumbs.borrow_mut().insert(path.clone(), image.clone());
                image
            }
            None => match self.thumbs.borrow().get(&path) {
                Some(image) => image,
                None => return,
            },
        };
        self.film_model.push(FilmItem { thumb, name: file_name(&path).into() });
        self.state.borrow_mut().film_indices.push(index);
        debug_assert_eq!(self.film_model.row_count(), self.state.borrow().film_indices.len());
    }

    // ------------------------------------------------------------------ settings and theme

    fn load_settings_into_ui(&self) {
        let ui = self.ui();
        let store = self.store.borrow();
        let s = &store.current;
        ui.set_setting_auto_copy(s.auto_copy_to_clipboard);
        ui.set_setting_ask_to_save(s.ask_to_save_edited);
        ui.set_setting_loop_folder(s.loop_folder_navigation);
        ui.set_setting_jpeg_quality(s.jpeg_quality as f32);
        ui.set_setting_theme_index(match s.theme {
            ThemePreference::System => 0,
            ThemePreference::Dark => 1,
            ThemePreference::Light => 2,
        });
        ui.set_setting_remember_recent(s.recent_files_enabled);
    }

    fn save_settings(&self) {
        if let Err(e) = self.store.borrow().save() {
            tracing::warn!("Settings could not be saved: {e}");
        }
    }

    fn on_setting_toggled(&self, name: &str, value: bool) {
        {
            let mut store = self.store.borrow_mut();
            let s = &mut store.current;
            match name {
                "auto-copy" => s.auto_copy_to_clipboard = value,
                "ask-to-save" => s.ask_to_save_edited = value,
                "loop-folder" => {
                    s.loop_folder_navigation = value;
                    self.nav.borrow_mut().loop_navigation = value;
                }
                "remember-recent" => s.recent_files_enabled = value,
                _ => return,
            }
        }
        self.save_settings();
    }

    fn on_jpeg_quality(&self, value: f32) {
        self.store.borrow_mut().current.jpeg_quality = value.round() as i32;
        self.save_settings();
    }

    fn on_theme_selected(&self, index: i32) {
        let preference = match index {
            1 => ThemePreference::Dark,
            2 => ThemePreference::Light,
            _ => ThemePreference::System,
        };
        self.store.borrow_mut().current.theme = preference;
        self.save_settings();
        // An explicit choice replaces the /theme= switch, as ApplyThemePreference did.
        self.forced_theme.borrow_mut().take();
        self.apply_theme();
    }

    fn apply_theme(&self) {
        let preference = self.store.borrow().current.theme;
        let dark = chrome::resolve_dark(self.forced_theme.borrow().as_deref(), preference);
        let ui = self.ui();
        let was_dark = ui.global::<crate::ui::Theme>().get_dark();
        chrome::apply_theme(&ui, dark);
        // This also runs for every WM_SETTINGCHANGE broadcast; the acrylic only depends on the theme.
        if dark != was_dark {
            self.refresh_acrylic_soon();
        }
    }
}
