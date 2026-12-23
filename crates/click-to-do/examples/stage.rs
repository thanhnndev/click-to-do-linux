//! Test stage for the overlay in a private headless compositor: a made-up desktop, a pointer and a keyboard that are
//! not real, and pictures of the result. Never run it in a session someone uses: it moves the pointer and types.
//!
//! ```text
//! stage show [page]            show the desktop; prints "x y w h text" (logical pixels) for every line on it
//! stage do STEP...             move X Y | down | up | right | middle | click X Y | drag X Y X Y | key NAME | hold NAME |
//!                              free | type TEXT | wait MS
//! stage shoot FILE             save what the screen shows
//! stage film DIR MS EVERY      the same again and again, as DIR/<ms>.png
//! ```
use click_to_do::demo::{Look, text_screen};
use click_to_do::geom::rect;
use click_to_do::paint::{Canvas, Color, Font};
use click_to_do::picture::Picture;
use std::os::fd::AsFd;
use std::time::Duration;
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_output, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop,
    globals::{GlobalList, GlobalListContents, registry_queue_init},
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1::ExtImageCaptureSourceV1 as Source,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 as Sources,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1::{self as frame, ExtImageCopyCaptureFrameV1 as Capture},
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1 as Captures, Options},
    ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1 as Session},
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Keyboards,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1 as LayerShell},
    zwlr_layer_surface_v1::{self as layer, Anchor, ZwlrLayerSurfaceV1 as Window},
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 as Pointers,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1 as Mouse,
};
use xkbcommon::xkb;

#[derive(Default)]
struct S {
    size: Option<(u32, u32)>,
    window: Option<(u32, u32)>,
    ready: bool,
}
macro_rules! on {
    ($p:ty, $d:ty, |$s:ident, $o:ident, $e:ident| $b:block) => {
        impl Dispatch<$p, $d> for S {
            fn event(
                $s: &mut S,
                $o: &$p,
                $e: <$p as wayland_client::Proxy>::Event,
                _: &$d,
                _: &Connection,
                _: &QueueHandle<S>,
            ) $b
        }
    };
}
on!(wl_registry::WlRegistry, GlobalListContents, |_s, _o, _e| {});
on!(Session, (), |s, _o, e| {
    if let session::Event::BufferSize { width, height } = e {
        s.size = Some((width, height));
    }
});
on!(Capture, (), |s, _o, e| {
    match e {
        frame::Event::Ready => s.ready = true,
        frame::Event::Failed { reason } => panic!("{reason:?}"),
        _ => {}
    }
});
on!(Window, (), |s, o, e| {
    if let layer::Event::Configure {
        serial,
        width,
        height,
    } = e
    {
        o.ack_configure(serial);
        s.window = Some((width, height));
    }
});
delegate_noop!(S: ignore wl_output::WlOutput);
delegate_noop!(S: ignore wl_seat::WlSeat);
delegate_noop!(S: ignore wl_shm::WlShm);
delegate_noop!(S: ignore wl_surface::WlSurface);
delegate_noop!(S: ignore wl_buffer::WlBuffer);
delegate_noop!(S: wl_shm_pool::WlShmPool);
delegate_noop!(S: wl_compositor::WlCompositor);
delegate_noop!(S: Sources);
delegate_noop!(S: Source);
delegate_noop!(S: Captures);
delegate_noop!(S: WpViewporter);
delegate_noop!(S: WpViewport);
delegate_noop!(S: LayerShell);
delegate_noop!(S: Pointers);
delegate_noop!(S: Mouse);
delegate_noop!(S: Keyboards);
delegate_noop!(S: Keyboard);

fn size(g: &GlobalList, q: &mut EventQueue<S>, s: &mut S) -> (Session, (i32, i32)) {
    let qh = q.handle();
    let out: wl_output::WlOutput = g.bind(&qh, 1..=4, ()).unwrap();
    let sources: Sources = g.bind(&qh, 1..=1, ()).unwrap();
    let captures: Captures = g.bind(&qh, 1..=1, ()).unwrap();
    let source = sources.create_source(&out, &qh, ());
    let session = captures.create_session(&source, Options::empty(), &qh, ());
    while s.size.is_none() {
        q.blocking_dispatch(s).unwrap();
    }
    let (w, h) = s.size.unwrap();
    (session, (w as i32, h as i32))
}

fn buffer(g: &GlobalList, qh: &QueueHandle<S>, p: &Picture) -> wl_buffer::WlBuffer {
    let shm: wl_shm::WlShm = g.bind(qh, 1..=1, ()).unwrap();
    let pool = shm.create_pool(p.shm().fd(), p.w * p.h * 4, qh, ());
    pool.create_buffer(0, p.w, p.h, p.w * 4, wl_shm::Format::Xrgb8888, qh, ())
}

/// The made-up desktop: two windows of text and a card with a QR code.
fn desktop(w: i32, h: i32, scale: f32, page: usize) -> (Picture, Vec<click_to_do::text::Line>) {
    let (sans, mono) = (
        Font::sans(false).unwrap(),
        Font::first(&[
            "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
            "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        ])
        .unwrap(),
    );
    let look = Look {
        w,
        h,
        scale,
        dark: false,
        size: 15.0,
    };
    let (mut p, mut truth) = text_screen(&look, &[&sans, &sans, &mono], page);
    let code = qrcodegen::QrCode::encode_text(
        "https://example.org/docs/getting-started",
        qrcodegen::QrCodeEcc::Medium,
    )
    .unwrap();
    let cell = (5.0 * scale) as i32;
    let n = code.size();
    let card = (n + 8) * cell;
    let at = rect(w - card - cell * 12, h - card - cell * 12, card, card);
    let mut c = Canvas::new(p.bytes_mut(), w, h);
    c.fill(&at, Color(255, 255, 255, 1.0));
    for y in 0..n {
        for x in 0..n {
            if code.get_module(x, y) {
                let r = rect(at.x + (x + 4) * cell, at.y + (y + 4) * cell, cell, cell);
                c.fill(&r, Color(0, 0, 0, 1.0));
            }
        }
    }
    truth.retain(|l| !l.rect.touches(&at));
    // Things to call and to write to, and numbers that are neither.
    let size = 15.0 * scale;
    for (i, t) in [
        "Hotline 1900 1009 - ĐT: 0912 345 678",
        "Office (028) 3829 5678, sales@example.org",
        "STK: 0381234567 - 1.250.000 đ - 22/12/2026",
    ]
    .iter()
    .enumerate()
    {
        let r = rect(
            at.x - (60.0 * scale) as i32,
            at.y - ((3 - i) as f32 * 34.0 * scale) as i32,
            sans.width(size, t) as i32,
            (22.0 * scale) as i32,
        );
        truth.retain(|l| !l.rect.touches(&r));
        c.fill(&r.grow((6.0 * scale) as i32), Color(255, 255, 255, 1.0));
        let base = r.y as f32 + 17.0 * scale;
        c.text(&sans, size, (r.x as f32, base), Color(20, 20, 20, 1.0), t);
        truth.push(click_to_do::text::Line {
            text: (*t).into(),
            rect: r,
        });
    }
    truth.push(click_to_do::text::Line {
        text: "[QR]".into(),
        rect: at,
    });
    (p, truth)
}

fn show(g: &GlobalList, q: &mut EventQueue<S>, page: usize) {
    let mut s = S::default();
    let qh = q.handle();
    let (_, (w, h)) = size(g, q, &mut s);
    let compositor: wl_compositor::WlCompositor = g.bind(&qh, 4..=6, ()).unwrap();
    let layers: LayerShell = g.bind(&qh, 1..=4, ()).unwrap();
    let views: WpViewporter = g.bind(&qh, 1..=1, ()).unwrap();
    let surface = compositor.create_surface(&qh, ());
    let win = layers.get_layer_surface(&surface, None, Layer::Bottom, "ctd-stage".into(), &qh, ());
    win.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
    win.set_exclusive_zone(-1);
    surface.commit();
    while s.window.is_none() {
        q.blocking_dispatch(&mut s).unwrap();
    }
    let (lw, lh) = s.window.unwrap();
    // On a turned screen the window's sides are swapped against the buffer's.
    let (w, h) = if (lw > lh) == (w > h) { (w, h) } else { (h, w) };
    let scale = w as f32 / lw as f32;
    let (p, truth) = desktop(w, h, scale, page);
    let view = views.get_viewport(&surface, &qh, ());
    view.set_destination(lw as i32, lh as i32);
    surface.attach(Some(&buffer(g, &qh, &p)), 0, 0);
    surface.damage_buffer(0, 0, w, h);
    surface.commit();
    q.roundtrip(&mut s).unwrap();
    for l in truth {
        let v = |v: i32| (v as f32 / scale) as i32;
        let r = l.rect;
        println!("{} {} {} {} {}", v(r.x), v(r.y), v(r.w), v(r.h), l.text);
    }
    loop {
        q.blocking_dispatch(&mut s).unwrap();
    }
}

fn shoot(g: &GlobalList, q: &mut EventQueue<S>, file: &str) {
    let mut s = S::default();
    let qh = q.handle();
    let (session, (w, h)) = size(g, q, &mut s);
    let p = Picture::new(w, h).unwrap();
    let f = session.create_frame(&qh, ());
    f.attach_buffer(&buffer(g, &qh, &p));
    f.damage_buffer(0, 0, w, h);
    f.capture();
    while !s.ready {
        q.blocking_dispatch(&mut s).unwrap();
    }
    std::fs::write(file, p.crop(&p.all()).png().unwrap()).unwrap();
}

fn film(g: &GlobalList, q: &mut EventQueue<S>, dir: &str, ms: u64, every: u64) {
    let mut s = S::default();
    let qh = q.handle();
    let t0 = std::time::Instant::now();
    let mut shots = Vec::new();
    while t0.elapsed() < Duration::from_millis(ms) {
        // A new session each time: an old one waits until something on the screen changes.
        let (session, (w, h)) = size(g, q, &mut s);
        let p = Picture::new(w, h).unwrap();
        let f = session.create_frame(&qh, ());
        f.attach_buffer(&buffer(g, &qh, &p));
        f.damage_buffer(0, 0, w, h);
        f.capture();
        s.ready = false;
        while !s.ready {
            q.blocking_dispatch(&mut s).unwrap();
        }
        f.destroy();
        session.destroy();
        shots.push((t0.elapsed().as_millis() as u64, p));
        let next = Duration::from_millis(shots.len() as u64 * every);
        std::thread::sleep(next.saturating_sub(t0.elapsed()));
    }
    for (t, p) in shots {
        std::fs::write(format!("{dir}/{t:04}.png"), p.crop(&p.all()).png().unwrap()).unwrap();
    }
}

fn play(g: &GlobalList, q: &mut EventQueue<S>, steps: &[String]) {
    let mut s = S::default();
    let qh = q.handle();
    let seat: wl_seat::WlSeat = g.bind(&qh, 1..=1, ()).unwrap();
    let mice: Pointers = g.bind(&qh, 1..=2, ()).unwrap();
    let boards: Keyboards = g.bind(&qh, 1..=1, ()).unwrap();
    let mouse = mice.create_virtual_pointer(Some(&seat), &qh, ());
    let board = boards.create_virtual_keyboard(&seat, &qh, ());
    let map = xkb::Keymap::new_from_names(
        &xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
        "",
        "",
        "us",
        "",
        None,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
    .unwrap();
    let text = map.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
    let mut m = click_to_do::picture::Shm::new(text.len() + 1).unwrap();
    m.bytes_mut()[..text.len()].copy_from_slice(text.as_bytes());
    board.keymap(1, m.fd().as_fd(), text.len() as u32 + 1);
    let t0 = std::time::Instant::now();
    let now = || t0.elapsed().as_millis() as u32 + 1000;
    // The size of the screen in logical pixels, from a window that is never shown.
    let compositor: wl_compositor::WlCompositor = g.bind(&qh, 4..=6, ()).unwrap();
    let layers: LayerShell = g.bind(&qh, 1..=4, ()).unwrap();
    let surface = compositor.create_surface(&qh, ());
    let win = layers.get_layer_surface(&surface, None, Layer::Bottom, "ctd-size".into(), &qh, ());
    win.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
    win.set_exclusive_zone(-1);
    surface.commit();
    while s.window.is_none() {
        q.blocking_dispatch(&mut s).unwrap();
    }
    let (w, h) = s.window.unwrap();
    win.destroy();

    let go = |x: &str, y: &str| {
        mouse.motion_absolute(now(), x.parse().unwrap(), y.parse().unwrap(), w, h);
        mouse.frame();
    };
    let button = |b: u32, down: bool| {
        use wayland_client::protocol::wl_pointer::ButtonState::{Pressed, Released};
        mouse.button(now(), b, if down { Pressed } else { Released });
        mouse.frame();
    };
    let keys = "\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0\0\0 ";
    let code = |k: &str| -> u32 {
        let c = match k {
            "esc" => '\x1b',
            "enter" => '\n',
            "back" => '\x08',
            "space" => ' ',
            k => k.chars().next().unwrap(),
        };
        keys.chars().position(|x| x == c).unwrap() as u32
    };
    let tap = |k: u32| {
        board.key(now(), k, 1);
        board.key(now(), k, 0);
    };
    let mut it = steps.iter().map(String::as_str);
    let settle = |q: &mut EventQueue<S>, s: &mut S, ms: u64| {
        q.roundtrip(s).unwrap();
        std::thread::sleep(Duration::from_millis(ms));
    };
    while let Some(step) = it.next() {
        let mut arg = || it.next().expect("argument");
        match step {
            "move" => go(arg(), arg()),
            "down" => button(0x110, true),
            "up" => button(0x110, false),
            "right" => [true, false]
                .map(|d| button(0x111, d))
                .into_iter()
                .collect(),
            "middle" => [true, false]
                .map(|d| button(0x112, d))
                .into_iter()
                .collect(),
            "click" => {
                go(arg(), arg());
                settle(q, &mut s, 20);
                button(0x110, true);
                button(0x110, false);
            }
            "drag" => {
                go(arg(), arg());
                settle(q, &mut s, 20);
                button(0x110, true);
                settle(q, &mut s, 20);
                let (x, y) = (arg(), arg());
                go(x, y);
                settle(q, &mut s, 20);
                button(0x110, false);
            }
            "key" => tap(code(arg())),
            "hold" => {
                // Bits of the usual modifiers in every xkb map.
                let bit = match arg() {
                    "shift" => 1,
                    "ctrl" => 4,
                    m => panic!("{m}"),
                };
                board.modifiers(bit, 0, 0, 0);
            }
            "free" => board.modifiers(0, 0, 0, 0),
            "type" => arg().chars().for_each(|c| tap(code(&c.to_string()))),
            "wait" => {
                let ms = arg().parse().unwrap();
                settle(q, &mut s, ms);
            }
            s => panic!("{s}?"),
        }
        settle(q, &mut s, 20);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let c = Connection::connect_to_env().expect("no Wayland");
    let (g, mut q) = registry_queue_init::<S>(&c).unwrap();
    match args[0].as_str() {
        "show" => show(&g, &mut q, args.get(1).map_or(0, |p| p.parse().unwrap())),
        "do" => play(&g, &mut q, &args[1..]),
        "shoot" => shoot(&g, &mut q, &args[1]),
        "film" => film(
            &g,
            &mut q,
            &args[1],
            args[2].parse().unwrap(),
            args[3].parse().unwrap(),
        ),
        a => panic!("{a}?"),
    }
}
