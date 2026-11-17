//! App-local macOS pinch bridge; iced 0.14 does not expose winit's pinch event.
use block2::RcBlock;
use objc2::{rc::Retained, runtime::AnyObject, MainThreadMarker};
use objc2_app_kit::{NSEvent, NSEventMask};

use crate::events::{external_sender, External};

pub struct Monitor(Retained<AnyObject>);

impl Drop for Monitor {
    fn drop(&mut self) {
        // This object is the monitor token returned by AppKit, kept on the main thread.
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

pub fn install() -> Option<Monitor> {
    let _main = MainThreadMarker::new()?;
    let tx = external_sender();
    let handler = RcBlock::new(move |event: std::ptr::NonNull<NSEvent>| {
        // AppKit owns the event for the entire callback and runs local monitors on main.
        let e = unsafe { event.as_ref() };
        if let Some(main) = MainThreadMarker::new() {
            if let Some(view) = e.window(main).and_then(|w| w.contentView()) {
                let p = e.locationInWindow();
                let _ = tx.send(External::Pinch {
                    delta: e.magnification() as f32,
                    x: p.x as f32,
                    y: (view.frame().size.height - p.y) as f32,
                });
            }
        }
        event.as_ptr()
    });
    // Returning the original event preserves normal AppKit handling.
    unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::Magnify, &handler) }
        .map(Monitor)
}
