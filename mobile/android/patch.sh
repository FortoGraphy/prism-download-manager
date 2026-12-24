#!/usr/bin/env bash
# Run from mobile/ after `tauri android init` (gen/ is recreated by it).
set -euo pipefail
app=src-tauri/gen/android/app
cp android/MainActivity.kt "$app/src/main/java/dev/prism/manager/MainActivity.kt"
echo '-keep, includedescriptorclasses class org.rustls.platformverifier.** { *; }' > "$app/rustls.pro"
cat >> "$app/build.gradle.kts" <<'GRADLE'

repositories {
    maven {
        url = uri("https://github.com/rustls/rustls-platform-verifier/raw/maven-archive/android-release-support/maven/")
        metadataSources { mavenPom(); artifact() }
    }
}

dependencies {
    implementation("org.rustls:rustls-platform-verifier:0.2.0")
}
GRADLE
