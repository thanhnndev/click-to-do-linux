//! The overlay window: takes one picture of the focused screen through `ext-image-copy-capture`, shows it on a layer
//! surface over everything, and lets the user act on it. Runs once and ends; nothing stays behind.

use crate::act;
use crate::aurora::{self, Aurora, Scene};
use crate::config::Options;
use crate::detect::Best;
use crate::draw::{self, Fonts, Item, hex};
use crate::geom::{Rect, rect};
use crate::motion::{self, Motion};
use crate::picture::Picture;
use crate::qr::{self, Code};
use crate::read;
use crate::tesseract::Tuning;
use crate::text::Line;
use crate::ui::{Action, Key, MouseButton, Outcome, Picked, Pointer, Reading, Ui};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region,
    wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1::ExtImageCaptureSourceV1 as Source,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 as Sources,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1 as Capture},
    ext_image_copy_capture_manager_v1::{
        ExtImageCopyCaptureManagerV1 as Captures, Options as CaptureOptions,
    },
    ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1 as Session},
};
use wayland_protocols::wp::alpha_modifier::v1::client::{
    wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1 as Opacity,
    wp_alpha_modifier_v1::WpAlphaModifierV1 as Opacities,
};
use wayland_protocols::wp::cursor_shape::v1::client::{
    wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1 as ShapeDevice},
    wp_cursor_shape_manager_v1::WpCursorShapeManagerV1 as Shapes,
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::{self as token, XdgActivationTokenV1 as Token},
    xdg_activation_v1::XdgActivationV1 as Activation,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1 as LayerShell},
    zwlr_layer_surface_v1::{self as layer, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};
use xkbcommon::xkb;

/// How long the compositor may take for the picture.
const PATIENCE: Duration = Duration::from_secs(3);

/// Time since the program started, on stderr when `CLICK_TO_DO_TIMES` is set. No content, only the names of steps.
struct Marks(Option<Instant>);
impl Marks {
    fn at(&self, what: &str) {
        if let Some(t) = self.0 {
            eprintln!("{:7.1} ms  {what}", t.elapsed().as_secs_f64() * 1e3);
        }
    }
}

enum Found {
    Fonts,
    /// Where text is; the words follow.
    Boxes(Vec<Rect>),
    Text(Result<Vec<Line>, String>),
    Codes(Vec<Code>),
    /// Phone calls are possible here.
    Calls,
}

/// Wakes the window's `poll` from other threads.
#[derive(Clone)]
struct Bell(Arc<OwnedFd>);
impl Bell {
    fn new() -> std::io::Result<Bell> {
        // SAFETY: a plain system call; the descriptor is new and owned from here on.
        unsafe {
            let fd = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK);
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(Bell(Arc::new(OwnedFd::from_raw_fd(fd))))
        }
    }
    fn ring(&self) {
        // SAFETY: writes eight bytes of a live value.
        unsafe { libc::write(self.0.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
    }
    fn quiet(&self) {
        let mut n = 0u64;
        // SAFETY: reads eight bytes into a live value.
        unsafe { libc::read(self.0.as_raw_fd(), (&raw mut n).cast(), 8) };
    }
}

struct Screen {
    out: wl_output::WlOutput,
    name: String,
}

/// One of the two pictures shown in turn.
struct Frame {
    picture: Picture,
    buffer: wl_buffer::WlBuffer,
    busy: bool,
    /// What it does not show yet.
    stale: Vec<Rect>,
}

/// What the compositor's events leave behind; the main code looks at it between events.
#[derive(Default)]
struct App {
    screens: Vec<Screen>,
    // Capture
    size: Option<(u32, u32)>,
    formats: Vec<wl_shm::Format>,
    sizes_done: bool,
    turned: u32,
    captured: Option<Result<(), String>>,
    // Window
    shown_at: Option<(u32, u32)>,
    closed: bool,
    drawing: bool,
    released: Vec<usize>,
    token: Option<String>,
    // Input
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    shape: Option<ShapeDevice>,
    enter: u32,
    serial: u32,
    keys: Option<xkb::State>,
    input: Vec<Input>,
}

enum Input {
    Motion(f64, f64),
    Button(MouseButton, bool, u32),
    Key(Key),
    /// Shift went up or down.
    Shift,
}

impl App {
    fn held(&self, what: &str) -> bool {
        self.keys
            .as_ref()
            .is_some_and(|k| k.mod_name_is_active(what, xkb::STATE_MODS_EFFECTIVE))
    }
    fn shift(&self) -> bool {
        self.held(xkb::MOD_NAME_SHIFT)
    }
    fn key(&self, code: u32) -> Option<Key> {
        use xkb::keysyms as k;
        let state = self.keys.as_ref()?;
        let code = xkb::Keycode::new(code + 8);
        let sym = state.key_get_one_sym(code);
        if self.held(xkb::MOD_NAME_CTRL) {
            return match sym.raw() {
                k::KEY_c | k::KEY_C => Some(Key::Copy),
                k::KEY_f | k::KEY_F => Some(Key::Find),
                k::KEY_a | k::KEY_A => Some(Key::All),
                _ => None,
            };
        }
        match sym.raw() {
            k::KEY_Escape => Some(Key::Escape),
            k::KEY_Return | k::KEY_KP_Enter => Some(Key::Enter),
            k::KEY_BackSpace => Some(Key::Backspace),
            _ if self.held(xkb::MOD_NAME_ALT) || self.held(xkb::MOD_NAME_LOGO) => None,
            _ => state
                .key_get_utf8(code)
                .chars()
                .next()
                .filter(|c| !c.is_control())
                .map(Key::Char),
        }
    }
}

macro_rules! on {
    ($proxy:ty, $data:ty, |$app:ident, $obj:ident, $event:ident, $user:ident, $qh:ident| $body:block) => {
        impl Dispatch<$proxy, $data> for App {
            fn event(
                $app: &mut App,
                $obj: &$proxy,
                $event: <$proxy as Proxy>::Event,
                $user: &$data,
                _: &Connection,
                $qh: &QueueHandle<App>,
            ) $body
        }
    };
}

on!(
    wl_registry::WlRegistry,
    GlobalListContents,
    |_a, _o, _e, _u, _q| {}
);
on!(wl_output::WlOutput, usize, |a, _o, e, i, _q| {
    if let wl_output::Event::Name { name } = e {
        a.screens[*i].name = name;
    }
});
on!(Session, (), |a, _o, e, _u, _q| {
    match e {
        session::Event::BufferSize { width, height } => a.size = Some((width, height)),
        session::Event::ShmFormat {
            format: WEnum::Value(f),
        } => a.formats.push(f),
        session::Event::Done => a.sizes_done = true,
        session::Event::Stopped => a.captured = Some(Err("the capture was stopped".into())),
        _ => {}
    }
});
on!(Capture, (), |a, _o, e, _u, _q| {
    match e {
        frame::Event::Transform {
            transform: WEnum::Value(t),
        } => a.turned = t as u32,
        frame::Event::Ready => a.captured = Some(Ok(())),
        frame::Event::Failed { reason } => {
            a.captured = Some(Err(format!("the capture failed ({reason:?})")))
        }
        _ => {}
    }
});
on!(ZwlrLayerSurfaceV1, (), |a, o, e, _u, _q| {
    match e {
        layer::Event::Configure {
            serial,
            width,
            height,
        } => {
            o.ack_configure(serial);
            a.shown_at = Some((width, height));
        }
        layer::Event::Closed => a.closed = true,
        _ => {}
    }
});
on!(wl_callback::WlCallback, (), |a, _o, _e, _u, _q| {
    a.drawing = false;
});
// The capture's buffer has no number and is never released.
on!(wl_buffer::WlBuffer, Option<usize>, |a, _o, _e, i, _q| {
    a.released.extend(i);
});
on!(Token, (), |a, _o, e, _u, _q| {
    if let token::Event::Done { token } = e {
        a.token = Some(token);
    }
});
on!(wl_seat::WlSeat, (), |a, seat, e, _u, qh| {
    if let wl_seat::Event::Capabilities {
        capabilities: WEnum::Value(c),
    } = e
    {
        // An object from before the last mouse or keyboard was unplugged stays dead when another one comes.
        if !c.contains(wl_seat::Capability::Pointer) {
            (a.pointer, a.shape, a.enter) = (None, None, 0);
        } else if a.pointer.is_none() {
            a.pointer = Some(seat.get_pointer(qh, ()));
        }
        if !c.contains(wl_seat::Capability::Keyboard) {
            (a.keyboard, a.keys) = (None, None);
        } else if a.keyboard.is_none() {
            a.keyboard = Some(seat.get_keyboard(qh, ()));
        }
    }
});
on!(wl_pointer::WlPointer, (), |a, _o, e, _u, _q| {
    match e {
        wl_pointer::Event::Enter {
            serial,
            surface_x,
            surface_y,
            ..
        } => {
            a.enter = serial;
            a.input.push(Input::Motion(surface_x, surface_y));
        }
        wl_pointer::Event::Motion {
            surface_x,
            surface_y,
            ..
        } => {
            // Only the last of several moves matters.
            if let Some(Input::Motion(x, y)) = a.input.last_mut() {
                (*x, *y) = (surface_x, surface_y);
            } else {
                a.input.push(Input::Motion(surface_x, surface_y));
            }
        }
        wl_pointer::Event::Button {
            serial,
            time,
            button,
            state,
        } => {
            // Codes from linux/input-event-codes.h.
            let b = match button {
                0x110 => MouseButton::Left,
                0x111 => MouseButton::Right,
                0x112 => MouseButton::Middle,
                _ => return,
            };
            a.serial = serial;
            let down = state == WEnum::Value(wl_pointer::ButtonState::Pressed);
            a.input.push(Input::Button(b, down, time));
        }
        _ => {}
    }
});
on!(wl_keyboard::WlKeyboard, (), |a, _o, e, _u, _q| {
    match e {
        wl_keyboard::Event::Keymap {
            format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
            fd,
            size,
        } => {
            // SAFETY: the compositor sends a read-only keymap of `size` bytes and does not change it.
            let map = unsafe {
                xkb::Keymap::new_from_fd(
                    &xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
                    fd,
                    size as usize,
                    xkb::KEYMAP_FORMAT_TEXT_V1,
                    xkb::KEYMAP_COMPILE_NO_FLAGS,
                )
            };
            a.keys = map.ok().flatten().map(|m| xkb::State::new(&m));
        }
        wl_keyboard::Event::Modifiers {
            mods_depressed,
            mods_latched,
            mods_locked,
            group,
            ..
        } => {
            if let Some(k) = &mut a.keys {
                k.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
            }
            a.input.push(Input::Shift);
        }
        wl_keyboard::Event::Key {
            serial,
            key,
            state: WEnum::Value(wl_keyboard::KeyState::Pressed),
            ..
        } => {
            a.serial = serial;
            let k = a.key(key);
            a.input.extend(k.map(Input::Key));
        }
        _ => {}
    }
});
delegate_noop!(App: wl_compositor::WlCompositor);
delegate_noop!(App: ignore wl_shm::WlShm);
delegate_noop!(App: wl_shm_pool::WlShmPool);
delegate_noop!(App: ignore wl_surface::WlSurface);
delegate_noop!(App: Sources);
delegate_noop!(App: Source);
delegate_noop!(App: Captures);
delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
delegate_noop!(App: wl_subcompositor::WlSubcompositor);
delegate_noop!(App: wl_subsurface::WlSubsurface);
delegate_noop!(App: Opacities);
delegate_noop!(App: Opacity);
delegate_noop!(App: ignore wl_region::WlRegion);
delegate_noop!(App: Shapes);
delegate_noop!(App: ShapeDevice);
delegate_noop!(App: Activation);
delegate_noop!(App: LayerShell);

/// The connection with its events and the bell of the workers.
struct Link {
    c: Connection,
    q: EventQueue<App>,
    bell: Bell,
}

impl Link {
    /// Handle what has come in, waiting up to `ms` for something (-1: as long as it takes).
    fn turn(&mut self, a: &mut App, ms: i32) -> Result<(), String> {
        let lost = |e: &dyn std::fmt::Display| format!("the compositor's connection broke: {e}");
        if self.q.dispatch_pending(a).map_err(|e| lost(&e))? > 0 {
            return Ok(());
        }
        self.c.flush().map_err(|e| lost(&e))?;
        let Some(guard) = self.q.prepare_read() else {
            return self.q.dispatch_pending(a).map(drop).map_err(|e| lost(&e));
        };
        let on = |fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let mut fds = [on(self.c.as_fd().as_raw_fd()), on(self.bell.0.as_raw_fd())];
        // SAFETY: two valid entries.
        unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
        if fds[1].revents != 0 {
            self.bell.quiet();
        }
        if fds[0].revents != 0 {
            guard.read().map_err(|e| lost(&e))?;
        } else {
            drop(guard);
        }
        self.q.dispatch_pending(a).map(drop).map_err(|e| lost(&e))
    }

    fn until(
        &mut self,
        a: &mut App,
        what: &str,
        done: impl Fn(&App) -> bool,
    ) -> Result<(), String> {
        let end = Instant::now() + PATIENCE;
        while !done(a) {
            if Instant::now() > end {
                return Err(format!("the compositor did not answer in time ({what})"));
            }
            self.turn(a, 100)?;
        }
        Ok(())
    }
}

/// Which of several screens has the focus; the first one if the compositor cannot be asked.
fn focused(screens: &[Screen]) -> usize {
    if screens.len() < 2 {
        return 0;
    }
    crate::compositor::focused_output()
        .and_then(|name| screens.iter().position(|s| s.name == name))
        .unwrap_or(0)
}

/// Only one overlay at a time.
fn alone() -> Option<std::fs::File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let f = std::fs::File::create(std::path::Path::new(&dir).join("click-to-do.lock")).ok()?;
    f.try_lock().ok()?;
    Some(f)
}

fn buffer(
    shm: &wl_shm::WlShm,
    p: &Picture,
    qh: &QueueHandle<App>,
    number: Option<usize>,
) -> wl_buffer::WlBuffer {
    let pool = shm.create_pool(p.shm().fd(), p.w * p.h * 4, qh, ());
    let b = pool.create_buffer(0, p.w, p.h, p.w * 4, wl_shm::Format::Xrgb8888, qh, number);
    pool.destroy();
    b
}

fn has_phone(l: &[Line]) -> bool {
    l.iter()
        .any(|l| !crate::contact::phones(&l.text).is_empty())
}

/// The aurora's surface over the window, with two small pictures shown in turn.
struct Lights {
    aurora: Aurora,
    surface: wl_surface::WlSurface,
    sub: wl_subsurface::WlSubsurface,
    pictures: [(Picture, wl_buffer::WlBuffer, bool); 2],
    due: f64,
}

/// The numbers of the aurora's buffers start here; the window's are 0 and 1.
const LIGHTS: usize = 10;

impl Lights {
    #[allow(clippy::too_many_arguments)]
    fn new(
        compositor: &wl_compositor::WlCompositor,
        subs: &wl_subcompositor::WlSubcompositor,
        shm: &wl_shm::WlShm,
        views: &WpViewporter,
        window: &wl_surface::WlSurface,
        (w, h): (i32, i32),
        qh: &QueueHandle<App>,
    ) -> Option<Lights> {
        let aurora = Aurora::new(w, h);
        let make = |i| {
            let p = Picture::new(aurora.w, aurora.h).ok()?;
            let pool = shm.create_pool(p.shm().fd(), p.w * p.h * 4, qh, ());
            let f = wl_shm::Format::Argb8888;
            let b = pool.create_buffer(0, p.w, p.h, p.w * 4, f, qh, Some(LIGHTS + i));
            pool.destroy();
            Some((p, b, false))
        };
        let pictures = [make(0)?, make(1)?];
        let surface = compositor.create_surface(qh, ());
        let sub = subs.get_subsurface(&surface, window, qh, ());
        sub.set_desync();
        // Clicks go through it.
        let nothing = compositor.create_region(qh, ());
        surface.set_input_region(Some(&nothing));
        nothing.destroy();
        views.get_viewport(&surface, qh, ()).set_destination(w, h);
        Some(Lights {
            aurora,
            surface,
            sub,
            pictures,
            due: 0.0,
        })
    }

    fn show(&mut self, now: f64, scene: &Scene, out: f32) {
        let Some((p, b, busy)) = self.pictures.iter_mut().find(|p| !p.2) else {
            return;
        };
        self.aurora.paint(p.bytes_mut(), now, scene, out);
        self.surface.attach(Some(b), 0, 0);
        self.surface.damage_buffer(0, 0, p.w, p.h);
        self.surface.commit();
        *busy = true;
    }
}

/// Start looking for text and codes; the model loads while the compositor still takes the picture.
fn readers(npu: bool, bell: Bell, to: Sender<Found>) -> Sender<(Arc<Picture>, f64)> {
    let (text_tx, text_rx) = channel::<(Arc<Picture>, f64)>();
    std::thread::spawn(move || {
        // What moves on the screen comes before the reading; the threads started from here inherit this.
        // SAFETY: a plain system call about this thread alone.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 5) };
        let send = |f| {
            let _ = to.send(f);
            bell.ring();
        };
        let finder = Best::open(npu);
        let Ok((p, scale)) = text_rx.recv() else {
            return;
        };
        std::thread::scope(|s| {
            s.spawn(|| {
                // Codes on a 2x screen are large: every second pixel is enough there.
                let step = scale.round().max(1.0) as usize;
                if let Ok(c) = qr::find(&p, step)
                    && !c.is_empty()
                {
                    send(Found::Codes(c));
                }
            });
            let mut phones = false;
            let boxes = finder.lines(&p, scale);
            drop(finder);
            send(Found::Text(boxes.and_then(|boxes| {
                send(Found::Boxes(boxes.clone()));
                let l = read::lines(&p, &boxes, read::READERS, Tuning::default(), |_| {});
                phones = l.as_ref().is_ok_and(|l| has_phone(l));
                l
            })));
            if phones && act::can_call() {
                send(Found::Calls);
            }
            // Hand back what the readers used; the overlay may stay open for a while.
            // SAFETY: takes no pointers.
            unsafe { libc::malloc_trim(0) };
        });
    });
    text_tx
}

/// Freeze the focused screen and let the user act on it. `colours`: start as a colour picker, without reading text.
pub fn run(colours: bool) -> Result<(), String> {
    let marks = Marks(std::env::var_os("CLICK_TO_DO_TIMES").map(|_| Instant::now()));
    // A second press of the shortcut while the overlay is open does nothing.
    let Some(_lock) = alone() else {
        return Ok(());
    };
    let options = Options::read(&crate::config::path());

    let bell = Bell::new().map_err(|e| e.to_string())?;
    let (to, found): (Sender<Found>, Receiver<Found>) = channel();
    let fonts: Arc<OnceLock<Option<Fonts>>> = Arc::default();
    {
        let (fonts, bell, to) = (fonts.clone(), bell.clone(), to.clone());
        std::thread::spawn(move || {
            fonts.get_or_init(Fonts::load);
            let _ = to.send(Found::Fonts);
            bell.ring();
        });
    }
    let read = (!colours).then(|| readers(options.npu, bell.clone(), to));

    let c = Connection::connect_to_env().map_err(|e| format!("no Wayland session: {e}"))?;
    let (globals, q) = registry_queue_init::<App>(&c).map_err(|e| e.to_string())?;
    let qh = q.handle();
    let mut link = Link { c, q, bell };
    let mut a = App::default();
    macro_rules! need {
        ($t:ty, $v:expr) => {
            globals.bind::<$t, _, _>(&qh, $v, ()).map_err(|_| {
                format!(
                    "this compositor does not offer {}",
                    <$t as Proxy>::interface().name
                )
            })?
        };
    }
    let compositor = need!(wl_compositor::WlCompositor, 4..=6);
    let shm = need!(wl_shm::WlShm, 1..=1);
    let seat = need!(wl_seat::WlSeat, 1..=7);
    let layers = need!(LayerShell, 1..=4);
    let sources = need!(Sources, 1..=1);
    let captures = need!(Captures, 1..=1);
    let viewporter = need!(WpViewporter, 1..=1);
    let shapes = globals.bind::<Shapes, _, _>(&qh, 1..=2, ()).ok();
    let opacities = globals.bind::<Opacities, _, _>(&qh, 1..=1, ()).ok();
    let activation = globals.bind::<Activation, _, _>(&qh, 1..=1, ()).ok();
    globals.contents().with_list(|l| {
        for g in l.iter().filter(|g| g.interface == "wl_output") {
            let i = a.screens.len();
            let out = globals.registry().bind(g.name, g.version.min(4), &qh, i);
            a.screens.push(Screen {
                out,
                name: String::new(),
            });
        }
    });
    if a.screens.is_empty() {
        return Err("no screen".into());
    }
    if a.screens.len() > 1 {
        link.q.roundtrip(&mut a).map_err(|e| e.to_string())?;
    }
    let out = a.screens[focused(&a.screens)].out.clone();
    marks.at("connected");

    // The picture is taken and the window asked for at the same time. The window has nothing to show until the picture
    // is there, so it cannot be on it.
    let session = captures.create_session(
        &sources.create_source(&out, &qh, ()),
        CaptureOptions::empty(),
        &qh,
        (),
    );
    let surface = compositor.create_surface(&qh, ());
    let window = layers.get_layer_surface(
        &surface,
        Some(&out),
        Layer::Overlay,
        "click-to-do".into(),
        &qh,
        (),
    );
    window.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
    window.set_exclusive_zone(-1);
    window.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    surface.commit();
    link.until(&mut a, "size of the picture", |a| {
        a.sizes_done || a.captured.is_some()
    })?;
    let (w, h) = a.size.ok_or("the compositor gave no picture size")?;
    if !a.formats.contains(&wl_shm::Format::Xrgb8888) {
        return Err("the compositor offers no 8-bit picture of this screen".into());
    }
    let taken = Picture::new(w as i32, h as i32).map_err(|e| e.to_string())?;
    let taken_buffer = buffer(&shm, &taken, &qh, None);
    let shot = session.create_frame(&qh, ());
    shot.attach_buffer(&taken_buffer);
    shot.damage_buffer(0, 0, taken.w, taken.h);
    shot.capture();
    link.until(&mut a, "picture", |a| a.captured.is_some())?;
    a.captured.take().ok_or("no picture")??;
    shot.destroy();
    session.destroy();
    taken_buffer.destroy();
    marks.at("picture taken");
    let picture = Arc::new(match a.turned {
        0 => taken,
        t => taken.upright(t).map_err(|e| e.to_string())?,
    });
    link.until(&mut a, "window", |a| a.shown_at.is_some() || a.closed)?;
    let (lw, lh) = a.shown_at.ok_or("the screen went away")?;
    if lw == 0 || lh == 0 {
        return Err("the window has no size".into());
    }
    let scale = picture.w as f64 / lw as f64;
    marks.at("window ready");
    let viewport = viewporter.get_viewport(&surface, &qh, ());
    viewport.set_destination(lw as i32, lh as i32);
    // The compositor fades the window: one number a frame here, no painting. Without it the window is just there.
    let opacity = opacities
        .filter(|_| options.animations)
        .map(|o| o.get_surface(&surface, &qh, ()));
    let mut opaque = if opacity.is_some() { 0.0 } else { 1.0 };
    let mut motion = Motion::new(options.animations, picture.h);
    let mut lights = globals
        .bind::<wl_subcompositor::WlSubcompositor, _, _>(&qh, 1..=1, ())
        .ok()
        .filter(|_| options.animations)
        .and_then(|s| {
            let size = (lw as i32, lh as i32);
            Lights::new(&compositor, &s, &shm, &viewporter, &surface, size, &qh)
        });
    let mut touched = 0.0;
    let mut focus = Rect::default();
    let clock = Instant::now();
    let now = || clock.elapsed().as_secs_f64() * 1e3;
    let mut opened = 0.0;
    // When each frame was handed over and how long it took to paint, for the marks.
    let mut pace: Vec<(f64, f64)> = Vec::new();
    let mut ui = Ui::new(picture.w, picture.h, scale as f32, colours);
    let mut frames: Vec<Frame> = Vec::new();
    let mut items: Vec<Item> = Vec::new();
    let mut boxes: Vec<Rect> = Vec::new();
    let mut shape = None;
    let mut dimmed = !ui.picker;
    let (mut first, mut seen) = (true, false);
    let chosen = loop {
        // Draw when something changed, the last frame is out, and one of the two pictures is free.
        let new = draw::items(
            &ui,
            &picture,
            fonts.get().and_then(Option::as_ref),
            &boxes,
            &mut motion,
            now(),
        );
        let mut damage = draw::changed(&items, &new);
        if dimmed == ui.picker || first {
            dimmed = !ui.picker;
            damage = vec![picture.all()];
        }
        for f in &mut frames {
            f.stale.extend(&damage);
        }
        let changed = !damage.is_empty();
        items = new;
        let free = frames.iter().position(|f| !f.busy).or_else(|| {
            (frames.len() < 2).then(|| {
                let p = Picture::new(picture.w, picture.h).ok()?;
                let i = frames.len();
                frames.push(Frame {
                    buffer: buffer(&shm, &p, &qh, Some(i)),
                    picture: p,
                    busy: false,
                    stale: vec![picture.all()],
                });
                Some(i)
            })?
        });
        // Something is owed when no free picture was there at the time of a change.
        let owed = changed || frames.iter().all(|f| !f.stale.is_empty());
        if first {
            // One frame's worth, so that the first picture already shows something.
            opened = now() - 1000.0 / 120.0;
        }
        let fade = motion::ease((now() - opened) / motion::OPEN);
        let paint = free.filter(|_| owed);
        if !a.drawing
            && let Some(o) = &opacity
            && opaque < 1.0
            && (paint.is_some() || !first)
        {
            opaque = fade;
            o.set_multiplier((opaque as f64 * u32::MAX as f64) as u32);
            if paint.is_none() {
                surface.frame(&qh, ());
                surface.commit();
                a.drawing = true;
            }
        }
        if let (false, Some(i)) = (a.drawing, paint) {
            let start = now();
            let f = &mut frames[i];
            let stale = draw::simplify(std::mem::take(&mut f.stale));
            let dim = if ui.picker { 0 } else { options.dim };
            for r in &stale {
                let fonts = fonts.get().and_then(Option::as_ref);
                draw::paint(&mut f.picture, &picture, &items, fonts, dim, r);
                surface.damage_buffer(r.x, r.y, r.w, r.h);
            }
            if first {
                marks.at("painted");
            }
            surface.attach(Some(&f.buffer), 0, 0);
            surface.frame(&qh, ());
            surface.commit();
            f.busy = true;
            a.drawing = true;
            if marks.0.is_some() {
                pace.push((now(), now() - start));
            }
            if first {
                link.c.flush().map_err(|e| e.to_string())?;
                marks.at("frozen picture handed over");
                // Only now: the readers' threads would make the first painting take 32 ms instead of 5.
                if let Some(r) = &read {
                    let _ = r.send((picture.clone(), scale));
                }
            }
            first = false;
        }
        // Asleep until something happens, unless something moves.
        let moving = motion.busy() || opaque < 1.0;
        let mut wait = if moving && !a.drawing { 4 } else { -1 };
        if let Some(l) = lights.as_mut().filter(|_| !first) {
            let t = now();
            // A new selection is answered at once.
            let picked = ui.picked_rect();
            if t >= l.due || picked != focus {
                focus = picked;
                let part = |r: Rect| {
                    let v = |v: i32| (v as f64 / scale) as i32;
                    rect(v(r.x), v(r.y), v(r.w), v(r.h))
                };
                let hide: Vec<Rect> = draw::panels(&items).map(part).collect();
                let scene = Scene {
                    reading: ui.reading == Reading::Working,
                    off: ui.picker,
                    focus: (ui.picked != Picked::Nothing).then(|| part(picked).grow(2)),
                    hide: &hide,
                };
                l.show(t, &scene, 1.0);
                l.due = l
                    .aurora
                    .next(&scene, t - touched)
                    .map_or(f64::MAX, |n| t + n);
            }
            if l.due < f64::MAX {
                let left = (l.due - now()).ceil().max(1.0) as i32;
                wait = if wait < 0 { left } else { wait.min(left) };
            }
        }
        link.turn(&mut a, wait)?;
        if !seen && !first && !a.drawing {
            seen = true;
            marks.at("frozen picture on the screen");
        }
        for i in a.released.drain(..) {
            match (i.checked_sub(LIGHTS), &mut lights) {
                (Some(i), Some(l)) => l.pictures[i].2 = false,
                _ => frames[i].busy = false,
            }
        }
        if !a.input.is_empty() {
            touched = now();
            if let Some(l) = lights.as_mut().filter(|l| l.due == f64::MAX) {
                l.due = 0.0;
            }
        }
        while let Ok(f) = found.try_recv() {
            match f {
                Found::Fonts => marks.at("fonts"),
                Found::Boxes(b) => {
                    marks.at("text found");
                    boxes = b;
                }
                Found::Text(Ok(l)) => {
                    marks.at("text read");
                    boxes.clear();
                    ui.set_text(l);
                    crate::snap::links(&picture, &ui.lines, &mut ui.links);
                    // The pointer may now be on or off one.
                    if ui.at.0 >= 0 {
                        ui.motion(ui.at, a.shift());
                    }
                }
                Found::Text(Err(e)) => {
                    boxes.clear();
                    ui.reading = Reading::Failed(e);
                }
                Found::Calls => {
                    ui.calls = true;
                    if !ui.bar.is_empty() {
                        ui.place();
                    }
                }
                Found::Codes(c) => {
                    marks.at("codes");
                    ui.set_codes(c);
                }
            }
        }
        if a.closed {
            break None;
        }
        let mut end = None;
        for i in std::mem::take(&mut a.input) {
            let out = match i {
                Input::Motion(x, y) => {
                    ui.motion(((x * scale) as i32, (y * scale) as i32), a.shift());
                    Outcome::Stay
                }
                Input::Shift => {
                    if ui.at.0 >= 0 {
                        ui.motion(ui.at, a.shift());
                    }
                    Outcome::Stay
                }
                Input::Button(b, down, t) => {
                    ui.button(b, down, a.shift(), t, |(x, y)| hex(picture.rgb(x, y)))
                }
                Input::Key(k) => ui.key(k),
            };
            match out {
                Outcome::Stay => {}
                Outcome::Close => {
                    end = Some(None);
                    break;
                }
                Outcome::Do(x) => {
                    end = Some(Some(x));
                    break;
                }
            }
        }
        if let Some(e) = end {
            break e;
        }
        let want = match ui.pointer() {
            Pointer::Cross => Shape::Crosshair,
            Pointer::Text => Shape::Text,
            Pointer::Hand => Shape::Pointer,
        };
        if let (Some(p), Some(s)) = (&a.pointer, &shapes)
            && a.enter != 0
            && shape != Some((a.enter, want))
        {
            let d = a.shape.get_or_insert_with(|| s.get_pointer(p, &qh, ()));
            d.set_shape(a.enter, want);
            shape = Some((a.enter, want));
        }
    };

    if let (Some(act), Some(x)) = (&activation, &chosen)
        && matches!(x, Action::Open(_) | Action::Call(_) | Action::Search(_))
    {
        let t = act.get_activation_token(&qh, ());
        t.set_serial(a.serial, &seat);
        t.set_surface(&surface);
        t.commit();
        let end = Instant::now() + Duration::from_millis(200);
        while a.token.is_none() && Instant::now() < end {
            link.turn(&mut a, 50)?;
        }
    }
    let token = a.token.take();
    let done = std::thread::scope(|s| -> Result<Result<(), String>, String> {
        // The action does not wait for the window to fade.
        let done = s.spawn(|| match &chosen {
            Some(x) => act::run(x, &picture, scale, &options, token.as_deref()),
            None => Ok(()),
        });
        if let Some(o) = opacity.as_ref().filter(|_| !a.closed) {
            // Keyboard and pointer go back at once.
            window.set_keyboard_interactivity(KeyboardInteractivity::None);
            let nothing = compositor.create_region(&qh, ());
            surface.set_input_region(Some(&nothing));
            let part = |v: i32| (v as f64 / scale) as i32;
            let r = ui.picked_rect();
            let scene = Scene {
                off: ui.picker,
                focus: (ui.picked != Picked::Nothing)
                    .then(|| rect(part(r.x), part(r.y), part(r.w), part(r.h)).grow(2)),
                ..Scene::default()
            };
            let start = now();
            while now() - start < motion::CLOSE && !a.closed {
                for i in a.released.drain(..) {
                    if let (Some(i), Some(l)) = (i.checked_sub(LIGHTS), &mut lights) {
                        l.pictures[i].2 = false;
                    }
                }
                let out = aurora::leaving(now() - start);
                if let Some(l) = &mut lights {
                    l.show(now(), &scene, out);
                }
                let left = opaque * out;
                o.set_multiplier((left as f64 * u32::MAX as f64) as u32);
                surface.frame(&qh, ());
                surface.commit();
                a.drawing = true;
                while a.drawing && !a.closed && now() - start < motion::CLOSE {
                    link.turn(&mut a, 10)?;
                }
            }
        }
        if let Some(l) = &lights {
            l.sub.destroy();
            l.surface.destroy();
        }
        window.destroy();
        surface.destroy();
        link.q.roundtrip(&mut a).map_err(|e| e.to_string())?;
        marks.at("closed");
        Ok(done
            .join()
            .unwrap_or_else(|_| Err("the action failed".into())))
    })?;
    marks.at("done");
    if marks.0.is_some() {
        // Frames in a row; a pause in between is not a slow frame.
        let mut gaps: Vec<f64> = pace.windows(2).map(|w| w[1].0 - w[0].0).collect();
        gaps.retain(|g| *g < 60.0);
        let mut paint: Vec<f64> = pace.iter().skip(1).map(|p| p.1).collect();
        for v in [&mut gaps, &mut paint] {
            v.sort_by(f64::total_cmp);
        }
        let q = |v: &[f64], p: f64| v.get((v.len() as f64 * p) as usize).copied().unwrap_or(0.0);
        eprintln!(
            "{} frames; apart p50 {:.1} p95 {:.1} p99 {:.1} ms; painting p50 {:.1} p95 {:.1} p99 {:.1} ms",
            pace.len(),
            q(&gaps, 0.5),
            q(&gaps, 0.95),
            q(&gaps, 0.99),
            q(&paint, 0.5),
            q(&paint, 0.95),
            q(&paint, 0.99)
        );
    }
    if done.is_ok() {
        // Threads that still read would only be waited for.
        // SAFETY: nothing is left to be written or cleaned up.
        unsafe { libc::_exit(0) };
    }
    done
}

/// Whether this compositor has what the overlay needs; the missing protocols otherwise.
pub fn missing() -> Result<Vec<&'static str>, String> {
    let c = Connection::connect_to_env().map_err(|e| format!("no Wayland session: {e}"))?;
    let (globals, _q) = registry_queue_init::<App>(&c).map_err(|e| e.to_string())?;
    let have: Vec<String> = globals
        .contents()
        .with_list(|l| l.iter().map(|g| g.interface.clone()).collect());
    Ok([
        "zwlr_layer_shell_v1",
        "ext_output_image_capture_source_manager_v1",
        "ext_image_copy_capture_manager_v1",
        "wp_viewporter",
        "ext_data_control_manager_v1",
    ]
    .into_iter()
    .filter(|n| !have.iter().any(|h| h == n))
    .collect())
}
