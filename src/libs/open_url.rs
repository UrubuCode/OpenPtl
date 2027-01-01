//! Opens an address outside the application: the browser, on every platform.
//!
//! On a computer this is the system's own command, through the `open` crate.
//! On Android that crate looks for `xdg-open`, which does not exist there, and
//! every login that starts in the browser failed before it began. The platform's
//! way is an `Intent` handed to the activity.

use anyhow::Result;

/// Opens `url` in whatever the system uses for it. Runs no shell.
#[cfg(not(target_os = "android"))]
pub fn open(url: &str) -> Result<()> {
    use anyhow::Context;
    open::that_detached(url).with_context(|| format!("Failed to open the browser at {url}"))
}

#[cfg(target_os = "android")]
pub use android::{init, open};

#[cfg(target_os = "android")]
mod android {
    use std::sync::Mutex;

    use anyhow::{anyhow, Result};
    use jni::objects::{JObject, JValue};
    use jni::{jni_sig, jni_str, JavaVM};

    /// The virtual machine and the activity, as the platform handed them over.
    ///
    /// Plain numbers because a raw pointer is not `Sync`. `android-activity`
    /// holds the global reference to the activity while the window lives.
    static PLATFORM: Mutex<Option<(usize, usize)>> = Mutex::new(None);

    /// Called once, from `android_main`.
    pub fn init(vm: *mut std::ffi::c_void, activity: *mut std::ffi::c_void) {
        if let Ok(mut platform) = PLATFORM.lock() {
            *platform = Some((vm as usize, activity as usize));
        }
    }

    pub fn open(url: &str) -> Result<()> {
        let (vm, activity) = PLATFORM
            .lock()
            .ok()
            .and_then(|platform| *platform)
            .ok_or_else(|| anyhow!("The browser cannot be opened before the window"))?;
        view(vm, activity, url).map_err(|error| anyhow!("Failed to open the browser: {error}"))
    }

    fn view(vm: usize, activity: usize, url: &str) -> jni::errors::Result<()> {
        // SAFETY: both came from `AndroidApp` and outlive every call here.
        let vm = unsafe { JavaVM::from_raw(vm as *mut _) };
        vm.attach_current_thread(|env| {
            // SAFETY: a global reference owned by `android-activity`. The
            // wrapper has no `Drop`, so it is only borrowed.
            let activity = unsafe { JObject::from_raw(env, activity as jni::sys::jobject) };
            let address = env.new_string(url)?;
            let uri = env
                .call_static_method(
                    jni_str!("android/net/Uri"),
                    jni_str!("parse"),
                    jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                    &[JValue::Object(&address)],
                )?
                .l()?;
            let action = env.new_string("android.intent.action.VIEW")?;
            let intent = env.new_object(
                jni_str!("android/content/Intent"),
                jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
                &[JValue::Object(&action), JValue::Object(&uri)],
            )?;
            env.call_method(
                &activity,
                jni_str!("startActivity"),
                jni_sig!("(Landroid/content/Intent;)V"),
                &[JValue::Object(&intent)],
            )?;
            Ok(())
        })
    }
}
