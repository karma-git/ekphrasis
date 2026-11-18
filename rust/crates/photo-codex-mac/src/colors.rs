//! The macOS colour panel sends chosen sRGB colours back into iced.
use block2::RcBlock;
use objc2::{rc::Retained, runtime::ProtocolObject, MainThreadMarker};
use objc2_app_kit::{NSColor, NSColorPanel, NSColorPanelColorDidChangeNotification, NSColorSpace};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol, NSOperationQueue};

use crate::events::{external_sender, External};

pub struct Panel {
    observer: Retained<ProtocolObject<dyn NSObjectProtocol>>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        // This token was returned by this notification centre, and is removed on main.
        let object: &objc2::runtime::AnyObject = (*self.observer).as_ref();
        unsafe { NSNotificationCenter::defaultCenter().removeObserver(object) };
    }
}

impl Panel {
    pub fn open(initial: &str) -> Option<Self> {
        let main = MainThreadMarker::new()?;
        let panel = NSColorPanel::sharedColorPanel(main);
        panel.setShowsAlpha(false);
        panel.setContinuous(true);
        if let Some(color) = crate::screens::photo::erase::parse_hex(initial) {
            panel.setColor(&NSColor::colorWithSRGBRed_green_blue_alpha(
                f64::from(color.r),
                f64::from(color.g),
                f64::from(color.b),
                1.0,
            ));
        }
        let tx = external_sender();
        let handler = RcBlock::new(move |_note: std::ptr::NonNull<NSNotification>| {
            let Some(main) = MainThreadMarker::new() else {
                return;
            };
            let panel = NSColorPanel::sharedColorPanel(main);
            if let Some(color) = panel
                .color()
                .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
            {
                let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                let hex = format!(
                    "#{:02x}{:02x}{:02x}",
                    byte(color.redComponent()),
                    byte(color.greenComponent()),
                    byte(color.blueComponent())
                );
                let _ = tx.send(External::Color(hex));
            }
        });
        let center = NSNotificationCenter::defaultCenter();
        // The observer is filtered to our panel; the sendable block runs on mainQueue.
        let observer = unsafe {
            center.addObserverForName_object_queue_usingBlock(
                Some(NSColorPanelColorDidChangeNotification),
                Some(&panel),
                Some(&NSOperationQueue::mainQueue()),
                &handler,
            )
        };
        panel.orderFront(None);
        Some(Self { observer })
    }
}
