# JNA and the UniFFI bindings call each other by name from native code.
-keep class com.sun.jna.** { *; }
-keepclassmembers class * extends com.sun.jna.** { public *; }
-dontwarn java.awt.**
-keep class app.prism.mobile.core.ffi.**$* implements com.sun.jna.** { *; }
-keep class app.prism.mobile.core.ffi.* implements com.sun.jna.** { *; }
-keep class * extends com.sun.jna.Structure { *; }
-keep interface * extends com.sun.jna.Library { *; }
-keep interface * extends com.sun.jna.Callback { *; }

# Called from Rust (crates/prism-mobile/src/android.rs).
-keep class app.prism.mobile.PrismNative { *; }

# The system's certificate check is found by its name from Rust.
-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }

# Reports of crashes stay readable: file names and lines are kept, names are in mapping.txt.
-keepattributes SourceFile,LineNumberTable
