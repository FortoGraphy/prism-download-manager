buildscript {
    dependencies {
        // AGP brings an older Kotlin; the newer one on this classpath wins.
        classpath(libs.kotlin.gradle)
    }
}

plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.compose) apply false
}
