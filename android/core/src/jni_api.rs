// JNI entry points for io.github.windusb.core.Core (Kotlin `object Core`).
//
// File descriptors: the ISO fd is detached from its ParcelFileDescriptor on
// the Kotlin side and owned (and closed) here. The USB fd stays owned by the
// UsbDeviceConnection; we only borrow it.

use std::cell::{Cell, RefCell};
use std::fs::File;
use std::os::fd::FromRawFd;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use jni::objects::{JObject, JString, JValue};
use jni::sys::{jbyteArray, jint, jstring};
use jni::JNIEnv;

use crate::block::BlockDevice;
use crate::i18n::{tr, tr_msg};
use crate::usb::UsbMassStorage;
use crate::{donate, flash, log};

static CANCEL: AtomicBool = AtomicBool::new(false);

fn get_string(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(|s| s.into()).unwrap_or_default()
}

fn new_string(env: &mut JNIEnv, s: &str) -> jstring {
    env.new_string(s).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

fn panic_text(p: Box<dyn std::any::Any + Send>) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "Internal error".into())
}

#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_setLanguage(mut env: JNIEnv, _this: JObject, tags: JString) {
    let tags = get_string(&mut env, &tags);
    crate::set_language(&tags);
}

#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_tr(mut env: JNIEnv, _this: JObject, s: JString) -> jstring {
    let s = get_string(&mut env, &s);
    new_string(&mut env, &tr(&s))
}

#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_trMsg(mut env: JNIEnv, _this: JObject, s: JString) -> jstring {
    let s = get_string(&mut env, &s);
    new_string(&mut env, &tr_msg(&s))
}

#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_version(mut env: JNIEnv, _this: JObject) -> jstring {
    new_string(&mut env, env!("CARGO_PKG_VERSION"))
}

#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_licenseText(mut env: JNIEnv, _this: JObject) -> jstring {
    new_string(&mut env, include_str!("../../../LICENSE"))
}

#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_paypalUrl(mut env: JNIEnv, _this: JObject) -> jstring {
    new_string(&mut env, donate::PAYPAL_URL)
}

#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_pixCode(mut env: JNIEnv, _this: JObject) -> jstring {
    new_string(&mut env, donate::PIX_CODE)
}

#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_qrModules(mut env: JNIEnv, _this: JObject, text: JString) -> jbyteArray {
    let text = get_string(&mut env, &text);
    let m = donate::qr_modules(&text);
    env.byte_array_from_slice(&m).map(|a| a.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// What kind of ISO this is: "W\t<1 if Windows 11 or unknown, else 0>" for
/// Windows, "D\t<volume label>" for a hybrid ISO written in DD mode, or
/// "E\t<translated reason>" if it can't be used. Takes ownership of `fd`.
#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_checkIso(mut env: JNIEnv, _this: JObject, fd: jint) -> jstring {
    let file = unsafe { File::from_raw_fd(fd) };
    let r = catch_unwind(AssertUnwindSafe(|| flash::identify(file))).unwrap_or_else(|p| Err(panic_text(p)));
    match r {
        Ok(flash::IsoKind::Image(img)) => {
            log("iso", &format!("DD image: {:?} ({} bytes)", img.label, img.size));
            new_string(&mut env, &format!("D\t{}", img.label))
        }
        Ok(flash::IsoKind::Windows(info)) => {
            log("iso", &format!("valid: {} ({} bytes, build {:?}, arch {:?})", info.install_name, info.install_size, info.build, info.arch));
            new_string(&mut env, &format!("W\t{}", info.is_windows_11() as u8))
        }
        Err(e) => {
            log("iso", &format!("invalid: {}", e));
            new_string(&mut env, &format!("E\t{}", tr_msg(&e)))
        }
    }
}

/// null if `name` is a usable local account name, else the translated reason.
#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_checkUserName(mut env: JNIEnv, _this: JObject, name: JString) -> jstring {
    let name = get_string(&mut env, &name);
    match crate::unattend::check_user_name(&name) {
        Ok(_) => std::ptr::null_mut(),
        Err(e) => new_string(&mut env, &tr_msg(&e)),
    }
}

/// Opens the drive and returns "Vendor Product|size in bytes".
/// Throws java.io.IOException if it does not answer as a mass storage device.
#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_probeDrive(
    mut env: JNIEnv,
    _this: JObject,
    usb_fd: jint,
    interface: jint,
    ep_in: jint,
    ep_out: jint,
) -> jstring {
    let r = catch_unwind(|| UsbMassStorage::open(usb_fd, interface as u16, ep_in as u8, ep_out as u8).map_err(|e| e.to_string()))
        .unwrap_or_else(|p| Err(panic_text(p)));
    match r {
        Ok(dev) => {
            let name = format!("{} {}", dev.vendor, dev.product).trim().to_string();
            new_string(&mut env, &format!("{}|{}", name, dev.size_bytes()))
        }
        Err(e) => {
            let _ = env.throw_new("java/io/IOException", e);
            std::ptr::null_mut()
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_io_github_windusb_core_Core_cancel(_env: JNIEnv, _this: JObject) {
    CANCEL.store(true, Ordering::SeqCst);
}

/// Which step of the job an (untranslated) progress message belongs to:
/// 0 format, 1 boot files, 2 install image, 3 finish, 4 DD image; -1 unknown.
fn stage_of(text: &str) -> i32 {
    match text {
        t if t.starts_with("Formatting drive") => 0,
        t if t.starts_with("Extracting boot files") => 1,
        t if t.starts_with("Writing install image") => 2,
        t if t.starts_with("Finishing writes") => 3,
        t if t.starts_with("Writing image") => 4,
        _ => -1,
    }
}

/// Sends progress to the Kotlin listener, at most every 150 ms unless the text changes.
struct JavaReporter<'a, 'e> {
    env: RefCell<&'a mut JNIEnv<'e>>,
    listener: &'a JObject<'e>,
    last: Cell<Option<Instant>>,
    last_text: RefCell<String>,
}

impl JavaReporter<'_, '_> {
    fn send(&self, text: &str, fraction: f64) {
        let now = Instant::now();
        let same = *self.last_text.borrow() == text;
        if same && self.last.get().is_some_and(|t| now - t < Duration::from_millis(150)) {
            return;
        }
        self.last.set(Some(now));
        *self.last_text.borrow_mut() = text.to_string();
        let mut env = self.env.borrow_mut();
        let Ok(js) = env.new_string(tr_msg(text)) else { return };
        let _ = env.call_method(
            self.listener,
            "onProgress",
            "(Ljava/lang/String;DI)V",
            &[JValue::Object(&js), JValue::Double(fraction), JValue::Int(stage_of(text))],
        );
        let _ = env.delete_local_ref(js);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
    }
}

impl flash::Reporter for JavaReporter<'_, '_> {
    fn progress(&self, text: &str, fraction: f64) {
        self.send(text, fraction.clamp(0.0, 1.0));
    }
    fn pulse(&self, text: &str) {
        self.send(text, -1.0);
    }
}

/// Runs the whole flash on the calling (background) thread.
/// Returns null on success, else the translated error. Takes ownership of `iso_fd`.
#[no_mangle]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_io_github_windusb_core_Core_flash<'e>(
    mut env: JNIEnv<'e>,
    _this: JObject<'e>,
    usb_fd: jint,
    interface: jint,
    ep_in: jint,
    ep_out: jint,
    drive_name: JString<'e>,
    iso_fd: jint,
    bypass_user: JString<'e>,
    listener: JObject<'e>,
) -> jstring {
    CANCEL.store(false, Ordering::SeqCst);
    let iso = unsafe { File::from_raw_fd(iso_fd) };
    let drive_name = get_string(&mut env, &drive_name);
    // null or "" = no Windows 11 bypass.
    let bypass_user = if bypass_user.is_null() { String::new() } else { get_string(&mut env, &bypass_user) };
    let bypass = Some(bypass_user.as_str()).filter(|u| !u.is_empty());

    let result = {
        let reporter = JavaReporter {
            env: RefCell::new(&mut env),
            listener: &listener,
            last: Cell::new(None),
            last_text: RefCell::new(String::new()),
        };
        catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
            let mut dev = UsbMassStorage::open(usb_fd, interface as u16, ep_in as u8, ep_out as u8)
                .map_err(|e| format!("Device not found: {}", e))?;
            log("flash", &format!("drive: {} {} {} bytes", dev.vendor, dev.product, dev.size_bytes()));
            flash::flash(&mut dev, &drive_name, iso, bypass, &CANCEL, &reporter)
        }))
        .unwrap_or_else(|p| Err(panic_text(p)))
    };
    match result {
        Ok(()) => {
            log("flash", "done");
            std::ptr::null_mut()
        }
        Err(e) => {
            log("flash", &format!("failed: {}", e));
            new_string(&mut env, &tr_msg(&e))
        }
    }
}
