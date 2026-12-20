//! Test tool: drives the pointer through `zwlr_virtual_pointer_v1`.
//!
//!   cargo run --example vpointer -- <width> <height> move 100 200 sleep 300 click
//!
//! Coordinates are absolute within a `width` x `height` area (the output).

use std::{thread, time::Duration};

use wayland_client::{
    globals::{registry_queue_init, GlobalListContents},
    protocol::{wl_pointer::ButtonState, wl_registry::WlRegistry},
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1, zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

struct S;

impl Dispatch<WlRegistry, GlobalListContents> for S {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as wayland_client::Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
wayland_client::delegate_noop!(S: ZwlrVirtualPointerManagerV1);
wayland_client::delegate_noop!(S: ZwlrVirtualPointerV1);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (w, h): (u32, u32) = (args[0].parse().unwrap(), args[1].parse().unwrap());
    let conn = Connection::connect_to_env().expect("wayland");
    let (globals, mut queue) = registry_queue_init::<S>(&conn).expect("registry");
    let qh = queue.handle();
    let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&qh, 1..=2, ()).expect("virtual pointer protocol");
    let ptr = manager.create_virtual_pointer(None, &qh, ());
    let mut t = 0u32;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "move" => {
                let (x, y): (u32, u32) = (args[i + 1].parse().unwrap(), args[i + 2].parse().unwrap());
                ptr.motion_absolute(t, x, y, w, h);
                ptr.frame();
                i += 3;
            }
            "click" => {
                ptr.button(t, 0x110, ButtonState::Pressed);
                ptr.frame();
                queue.roundtrip(&mut S).unwrap();
                thread::sleep(Duration::from_millis(40));
                ptr.button(t + 40, 0x110, ButtonState::Released);
                ptr.frame();
                i += 1;
            }
            "sleep" => {
                queue.roundtrip(&mut S).unwrap();
                thread::sleep(Duration::from_millis(args[i + 1].parse().unwrap()));
                i += 2;
            }
            other => panic!("unknown step {other}"),
        }
        t += 50;
        queue.roundtrip(&mut S).unwrap();
    }
}
