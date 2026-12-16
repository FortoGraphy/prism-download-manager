pluginManagement {
    repositories {
        google()
        // Use Google's mirror as a fallback when Maven Central is temporarily unavailable.
        maven {
            url = uri("https://maven-central.storage-download.googleapis.com/maven2/")
        }
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        // Several Android Gradle Plugin transitive dependencies are hosted on Maven Central.
        // Keep a second endpoint available to avoid a single-repository outage breaking CI.
        maven {
            url = uri("https://maven-central.storage-download.googleapis.com/maven2/")
        }
        mavenCentral()
    }
}

rootProject.name = "PrismAndroid"
include(":app")
