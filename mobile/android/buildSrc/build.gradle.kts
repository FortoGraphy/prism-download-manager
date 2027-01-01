// Plain Java, so the build needs no Kotlin DSL plugin. Tasks used by app/build.gradle.kts.
plugins { java }

repositories { mavenCentral() }

dependencies {
    implementation(gradleApi())
    implementation(localGroovy())
    testImplementation("junit:junit:4.13.2")
}

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}
