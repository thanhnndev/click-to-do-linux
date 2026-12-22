//! Copying. On Wayland the program that copied has to stay to hand the data over, so a second, small process does that
//! after the overlay has gone and ends when something else is copied. The data reaches it through a pipe and stays in
//! memory.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{
        self as device, EVT_DATA_OFFER_OPCODE, ExtDataControlDeviceV1 as Device,
    },
    ext_data_control_manager_v1::ExtDataControlManagerV1 as Manager,
    ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1 as Offer},
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1 as Source},
};

pub const TEXT: &str = "text";
pub const PNG: &str = "image/png";
/// The argument that makes this program the holder.
pub const HOLD: &str = "--hold-clipboard";

/// Put `data` on the clipboard: starts the holder and returns.
pub fn copy(kind: &str, data: &[u8]) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut c = Command::new(me)
        .args([HOLD, kind])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("cannot copy: {e}"))?;
    c.stdin
        .take()
        .ok_or("no pipe")?
        .write_all(data)
        .map_err(|e| format!("cannot copy: {e}"))
}

struct Holder {
    data: Vec<u8>,
    done: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Holder {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<Source, ()> for Holder {
    fn event(
        s: &mut Self,
        _: &Source,
        e: source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            source::Event::Send { fd, .. } => {
                // A reader that goes away early is its own business.
                let _ = std::fs::File::from(fd).write_all(&s.data);
            }
            source::Event::Cancelled => s.done = true,
            _ => {}
        }
    }
}
impl Dispatch<Device, ()> for Holder {
    fn event(
        s: &mut Self,
        _: &Device,
        e: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            // What others copy is of no interest here.
            device::Event::DataOffer { id } => id.destroy(),
            device::Event::Finished => s.done = true,
            _ => {}
        }
    }
    event_created_child!(Holder, Device, [EVT_DATA_OFFER_OPCODE => (Offer, ())]);
}
impl Dispatch<Offer, ()> for Holder {
    fn event(
        _: &mut Self,
        _: &Offer,
        _: offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
delegate_noop!(Holder: ignore wl_seat::WlSeat);
delegate_noop!(Holder: Manager);

/// Offer what comes in on standard input until something else is copied.
pub fn hold(kind: &str) -> Result<(), String> {
    let mut data = Vec::new();
    std::io::stdin()
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    data.shrink_to_fit();
    let c = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut q) = registry_queue_init::<Holder>(&c).map_err(|e| e.to_string())?;
    let qh = q.handle();
    let m: Manager = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
    let s = m.create_data_source(&qh, ());
    let types: &[&str] = if kind == PNG {
        &[PNG]
    } else {
        &[
            "text/plain;charset=utf-8",
            "text/plain",
            "UTF8_STRING",
            "TEXT",
            "STRING",
        ]
    };
    types.iter().for_each(|t| s.offer(t.to_string()));
    m.get_data_device(&seat, &qh, ()).set_selection(Some(&s));
    let mut h = Holder { data, done: false };
    while !h.done {
        q.blocking_dispatch(&mut h).map_err(|e| e.to_string())?;
    }
    Ok(())
}
