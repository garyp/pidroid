//! The JNI entry point of `libpidroid_html_text.so`, loaded only by Android's isolated
//! `app.pidroid.html.HtmlTextService` process (`HtmlTextNative.convert`).

use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JByteArray, JObject};
use jni::sys::jint;
use jni::EnvUnowned;

/// `byte[] HtmlTextNative.convert(byte[] html, int maxOut)`: [`crate::convert`] on the wire
/// ([`crate::encode`]). A conversion error is thrown as a `RuntimeException`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_html_HtmlTextNative_convert<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    html: JByteArray<'caller>,
    max_out: jint,
) -> JByteArray<'caller> {
    unowned_env
        .with_env(|env| -> Result<JByteArray<'caller>, jni::errors::Error> {
            let html = env.convert_byte_array(&html)?;
            let max_out = usize::try_from(max_out).unwrap_or(0);
            match crate::convert(&html, max_out) {
                Ok(text) => env.byte_array_from_slice(&crate::encode(&text)),
                Err(e) => Err(jni::errors::Error::ParseFailed(e.to_string())),
            }
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}
