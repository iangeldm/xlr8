//! `Cmd+Q`, Quit from the Dock, logging out and shutting down on macOS
//! (SPEC 38).
//!
//! All of them send `terminate:`, and winit 0.30's application delegate does
//! not implement `applicationShouldTerminate:`, so AppKit would end the
//! process without a `CloseRequested`. The method is added to winit's
//! delegate class at run time: it asks the app for its safe close and
//! cancels the termination.

use std::sync::{Mutex, MutexGuard, PoisonError};

use objc2::ffi;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Sel};
use objc2::sel;
use objc2_app_kit::{NSApplication, NSApplicationTerminateReply, NSEventType};
use objc2_foundation::MainThreadMarker;

/// winit's `NSApplicationDelegate` class.
const WINIT_DELEGATE: &str = "WinitApplicationDelegate";

/// Asks the app to close; `false` when its event loop is gone.
type Quit = Box<dyn Fn() -> bool + Send>;

static QUIT: Mutex<Option<Quit>> = Mutex::new(None);

fn quit_handler() -> MutexGuard<'static, Option<Quit>> {
    QUIT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Routes every termination request to `quit`. Call once, on the main
/// thread, after the event loop was built.
pub fn install(quit: impl Fn() -> bool + Send + 'static) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: reading the delegate on the main thread.
    let delegate = unsafe { app.delegate() }.ok_or("no application delegate")?;
    // SAFETY: a protocol object points at an Objective-C object, alive while
    // `delegate` is retained.
    let class = unsafe { (*Retained::as_ptr(&delegate).cast::<AnyObject>()).class() };
    if class.name() != WINIT_DELEGATE {
        return Err(format!("unexpected delegate class {}", class.name()));
    }
    add_method(class)?;
    *quit_handler() = Some(Box::new(quit));
    // AppKit notes what a delegate implements when it is set: set it again.
    app.setDelegate(None);
    app.setDelegate(Some(&delegate));
    Ok(())
}

/// Adds `applicationShouldTerminate:` to `class`, which must not have it.
fn add_method(class: &AnyClass) -> Result<(), String> {
    let selector = sel!(applicationShouldTerminate:);
    if class.instance_method(selector).is_some() {
        return Err(format!("{} already answers it", class.name()));
    }
    type Method = extern "C" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize;
    // SAFETY: the runtime calls the pointer with the signature its type
    // string declares (`NSUInteger (id, SEL, id)`), which is `Method`'s.
    let added = unsafe {
        let imp = std::mem::transmute::<Method, unsafe extern "C" fn()>(should_terminate);
        ffi::class_addMethod(
            std::ptr::from_ref(class).cast_mut().cast(),
            selector.as_ptr(),
            Some(imp),
            c"Q@:@".as_ptr(),
        )
    };
    if objc2::runtime::Bool::from_raw(added).as_bool() {
        Ok(())
    } else {
        Err(format!("cannot add the method to {}", class.name()))
    }
}

extern "C" fn should_terminate(_this: *mut AnyObject, _cmd: Sel, _sender: *mut AnyObject) -> usize {
    let reply = if held_key_repeat() {
        NSApplicationTerminateReply::NSTerminateCancel
    } else {
        match quit_handler().as_ref() {
            Some(quit) if quit() => NSApplicationTerminateReply::NSTerminateCancel,
            _ => NSApplicationTerminateReply::NSTerminateNow,
        }
    };
    reply.0
}

/// Whether this request comes from the repetition of a held `Cmd+Q`, which
/// must not count as a second close.
fn held_key_repeat() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: the current event is read on the main thread; `isARepeat` is
    // only asked of a key event.
    unsafe {
        app.currentEvent()
            .is_some_and(|event| event.r#type() == NSEventType::KeyDown && event.isARepeat())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use objc2::runtime::{ClassBuilder, NSObject};
    use objc2::{ClassType, msg_send, msg_send_id};

    use super::*;

    #[test]
    fn the_added_method_cancels_and_asks_the_app_to_close() {
        let class = ClassBuilder::new("XLR8QuitTestDelegate", NSObject::class())
            .expect("a new class")
            .register();
        add_method(class).expect("added");
        assert!(add_method(class).is_err(), "it is already there");

        // SAFETY: `new` of an `NSObject` subclass without ivars.
        let object: Retained<AnyObject> = unsafe { msg_send_id![class, new] };
        let ask = || -> usize {
            let sender: *const AnyObject = std::ptr::null();
            // SAFETY: the method added above, with a null sender it ignores.
            unsafe { msg_send![&object, applicationShouldTerminate: sender] }
        };

        let asked = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&asked);
        *quit_handler() = Some(Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            true
        }));
        assert_eq!(ask(), NSApplicationTerminateReply::NSTerminateCancel.0);
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        // Without an event loop the termination goes on.
        *quit_handler() = Some(Box::new(|| false));
        assert_eq!(ask(), NSApplicationTerminateReply::NSTerminateNow.0);
        *quit_handler() = None;
    }
}
