//! Android: the certificate check of the system is reached through Java, so the library needs
//! the app's context once, before the first connection.

use jni::EnvUnowned;
use jni::objects::{JClass, JObject};

/// `PrismNative.init(context)` in Kotlin.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_prism_mobile_PrismNative_init<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    context: JObject<'l>,
) {
    env.with_env(|env| rustls_platform_verifier::android::init_with_env(env, context))
        .resolve::<jni::errors::LogErrorAndDefault>()
}
