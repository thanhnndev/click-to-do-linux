//! What the compositor offers for the screen tools: globals, and the capture formats of every output.
//! Prints names and sizes only; no picture is taken.
use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1::ExtImageCaptureSourceV1 as Source,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1 as Sources,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1 as Manager, Options},
    ext_image_copy_capture_session_v1::{self as session, ExtImageCopyCaptureSessionV1 as Session},
};

#[derive(Default)]
struct P {
    globals: Vec<(u32, String, u32)>,
}
impl Dispatch<wl_registry::WlRegistry, ()> for P {
    fn event(
        s: &mut Self,
        _: &wl_registry::WlRegistry,
        e: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = e
        {
            s.globals.push((name, interface, version));
        }
    }
}
impl Dispatch<Session, u32> for P {
    fn event(
        _: &mut Self,
        _: &Session,
        e: session::Event,
        out: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            session::Event::BufferSize { width, height } => {
                println!("output {out}: buffer {width}x{height}")
            }
            session::Event::ShmFormat {
                format: WEnum::Value(f),
            } => println!("output {out}: shm {f:?}"),
            session::Event::DmabufFormat { format, modifiers } => println!(
                "output {out}: dmabuf {} ({} modifiers)",
                String::from_utf8_lossy(&format.to_le_bytes()),
                modifiers.len() / 8
            ),
            e => println!("output {out}: {e:?}"),
        }
    }
}
impl Dispatch<wl_output::WlOutput, ()> for P {
    fn event(
        _: &mut Self,
        _: &wl_output::WlOutput,
        e: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        println!("  wl_output {e:?}");
    }
}
delegate_noop!(P: ignore Sources);
delegate_noop!(P: ignore Source);
delegate_noop!(P: ignore Manager);

fn main() {
    let c = Connection::connect_to_env().expect("no Wayland");
    let mut q = c.new_event_queue::<P>();
    let qh = q.handle();
    let reg = c.display().get_registry(&qh, ());
    let mut p = P::default();
    q.roundtrip(&mut p).unwrap();
    let mut g = p.globals.clone();
    g.sort_by(|a, b| a.1.cmp(&b.1));
    for (_, i, v) in &g {
        println!("{i} v{v}");
    }
    let find = |n: &str| g.iter().find(|x| x.1 == n).map(|x| x.0);
    if let (Some(s), Some(m)) = (
        find("ext_output_image_capture_source_manager_v1"),
        find("ext_image_copy_capture_manager_v1"),
    ) {
        let s: Sources = reg.bind(s, 1, &qh, ());
        let m: Manager = reg.bind(m, 1, &qh, ());
        for o in g.iter().filter(|x| x.1 == "wl_output") {
            let out: wl_output::WlOutput = reg.bind(o.0, 4, &qh, ());
            m.create_session(&s.create_source(&out, &qh, ()), Options::empty(), &qh, o.0);
        }
    }
    q.roundtrip(&mut p).unwrap();
    q.roundtrip(&mut p).unwrap();
}
