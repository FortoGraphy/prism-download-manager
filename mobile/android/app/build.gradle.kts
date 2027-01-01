import java.util.Properties
import prism.Icons
import prism.MergeTexts

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

val repo: File = rootDir.parentFile.parentFile

// Several people (or agents) can build at the same time, each with an own folder for the output:
// -Pprism.build=C:/somewhere (and --project-cache-dir beside it), see mobile/tools/android-run.ps1.
providers.gradleProperty("prism.build").orNull?.let { layout.buildDirectory = file(it) }

// The key lives outside the repo and stays the same forever, so an update keeps the data.
// Without it (another computer) a debug APK is signed with that computer's debug key. A release so
// signed couldn't be installed over the real one, so it isn't built, unless -Pprism.debugkey says to.
val signingFile = file(
    providers.gradleProperty("prism.signing").orNull
        ?: "${rootDir.parentFile.parentFile.parentFile}/PrismBuild/keys/signing.properties",
)

android {
    namespace = "app.prism.mobile"
    compileSdk = 36
    buildToolsVersion = "36.1.0"

    defaultConfig {
        applicationId = "app.prism.mobile"
        minSdk = 29
        targetSdk = 36
        versionCode = 10
        versionName = "0.1.0 beta"
        testInstrumentationRunner = "app.prism.mobile.Runner"
        ndk { abiFilters += abis() }
    }

    signingConfigs {
        if (signingFile.isFile) {
            create("prism") {
                val p = Properties().apply { signingFile.inputStream().use { load(it) } }
                storeFile = signingFile.resolveSibling(p.getProperty("storeFile"))
                storePassword = p.getProperty("storePassword")
                keyAlias = p.getProperty("keyAlias")
                keyPassword = p.getProperty("keyPassword")
            }
        }
    }

    buildTypes {
        val key = signingConfigs.findByName("prism") ?: signingConfigs.getByName("debug")
        // The same key for both, so one can be installed over the other.
        debug { signingConfig = key }
        release {
            signingConfig = key
            // Off only for making the baseline profile (mobile/tools/android-profile.ps1).
            val small = providers.gradleProperty("prism.minify").orNull != "false"
            isMinifyEnabled = small
            isShrinkResources = small
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    packaging {
        // ffmpeg, yt-dlp and qjs are programs named lib*.so: they must be files on the disk.
        jniLibs.useLegacyPackaging = true
        // The tools are stripped by their own build; Gradle must not touch them.
        jniLibs.keepDebugSymbols += "**/*.so"
        resources.excludes += setOf("META-INF/*.version", "META-INF/{AL2.0,LGPL2.1}", "DebugProbesKt.bin", "kotlin/**", "**/*.kotlin_builtins")
    }

    androidResources {
        // One language file is read at a time by I18n; Android's own strings follow the system.
        localeFilters += listOf("en", "cs", "es", "in", "zh")
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
        // The tests read the merged texts and the generated icons of the build.
        unitTests.all {
            it.systemProperty("prism.repo", repo.path)
        }
        animationsDisabled = true
    }

    lint {
        abortOnError = false
        checkReleaseBuilds = false
    }
}

kotlin {
    compilerOptions {
        optIn.addAll(
            "androidx.compose.foundation.ExperimentalFoundationApi",
            "androidx.compose.foundation.layout.ExperimentalLayoutApi",
            "androidx.compose.ui.text.ExperimentalTextApi",
            "kotlinx.coroutines.ExperimentalCoroutinesApi",
        )
    }
}

/** `-Pprism.abis=x86_64` builds only what the emulator needs. */
fun abis(): List<String> =
    providers.gradleProperty("prism.abis").orNull?.split(',') ?: listOf("arm64-v8a", "x86_64")

// ----- the Rust core ------------------------------------------------------------------------

/**
 * Builds `libprism_mobile.so` and its Kotlin bindings in WSL (`mobile/tools/core-android.sh`).
 * `-Pprism.core=last` takes the last good build instead, for work on screens while the core is
 * being changed.
 */
abstract class CoreTask @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE) abstract val sources: ConfigurableFileCollection
    @get:Input abstract val abis: ListProperty<String>
    @get:Input abstract val mode: Property<String>
    @get:Internal abstract val script: RegularFileProperty
    @get:OutputDirectory abstract val libs: DirectoryProperty
    @get:OutputDirectory abstract val bindings: DirectoryProperty

    @TaskAction
    fun run() {
        exec.exec {
            commandLine(
                "powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script.get().asFile.path,
                "-Abis", abis.get().joinToString(","), "-Mode", mode.get(),
                "-Libs", libs.get().asFile.path, "-Bindings", bindings.get().asFile.path,
            )
        }
    }
}

/** ffmpeg, Python and yt-dlp aren't in the repo; without them the app would build and no video would download. */
abstract class CheckVideoTools : DefaultTask() {
    @get:Input abstract val paths: ListProperty<String>

    @TaskAction
    fun run() {
        val missing = paths.get().filterNot { File(it).isFile }
        if (missing.isNotEmpty()) throw GradleException("The video tools are missing (mobile/tools/android makes them): $missing")
    }
}

/** Another key means another app to Android: people would have to uninstall Prism and lose their list. */
abstract class CheckKey : DefaultTask() {
    @get:Input abstract val found: Property<Boolean>
    @get:Input abstract val wanted: Property<String>

    @TaskAction
    fun run() {
        if (!found.get()) throw GradleException("Prism's key isn't at ${wanted.get()} (-Pprism.signing=<file>). For a release only to try, add -Pprism.debugkey.")
    }
}

val checkKey = tasks.register<CheckKey>("checkKey") {
    found = signingFile.isFile || providers.gradleProperty("prism.debugkey").isPresent
    wanted = signingFile.path
}
tasks.matching { it.name == "preReleaseBuild" }.configureEach { dependsOn(checkKey) }

val videoTools = tasks.register<CheckVideoTools>("checkVideoTools") {
    paths = abis().flatMap { abi ->
        listOf("libffmpeg", "libffprobe", "libavcodec", "libpython3.14", "libpyapp", "libpystd", "libytdlp", "libqjs")
            .map { projectDir.resolve("src/main/jniLibs/$abi/$it.so").path }
    }
    outputs.upToDateWhen { false }
}

val core = tasks.register<CoreTask>("buildCore") {
    group = "prism"
    description = "Builds the Rust core for Android and its Kotlin bindings."
    dependsOn(videoTools)
    script = repo.resolve("mobile/tools/core-android.ps1")
    abis = abis()
    mode = providers.gradleProperty("prism.core").orElse("build")
    // With "last" the result comes from the finished core and not from the sources; without this
    // line a newer one would never be taken.
    if (mode.get() == "last") sources.from(fileTree(repo.resolveSibling("PrismBuild/android/core-last")), script)
    else sources.from(
        fileTree(repo.resolve("crates")) { include("**/*.rs", "**/Cargo.toml", "**/*.sql", "**/*.json", "**/uniffi.toml") },
        fileTree(repo.resolve("vendor/unrar")) { include("**/*.rs", "**/Cargo.toml", "**/*.cpp", "**/*.hpp") },
        repo.resolve("Cargo.toml"),
        repo.resolve("Cargo.lock"),
        script,
        repo.resolve("mobile/tools/core-android.sh"),
        rootDir.resolve("uniffi.toml"),
    )
}

// ----- texts and icons ------------------------------------------------------------------------

val texts = tasks.register<MergeTexts>("mergeTexts") {
    group = "prism"
    description = "Merges the catalogs of texts and checks the texts used in the code."
    // Later ones win.
    catalogs.from(
        listOf("app/src/locales", "mobile/i18n").flatMap { dir -> listOf("cs", "en", "es", "id", "zh").map { repo.resolve("$dir/$it.json") } },
        fileTree(repo.resolve("mobile/i18n/app")) { include("*.json") },
    )
    code.from(fileTree("src/main/kotlin") { include("**/*.kt") })
}

val icons = tasks.register<Icons>("prismIcons") {
    group = "prism"
    description = "Turns Prism's SVG icons into Kotlin and vector drawables."
    svg.from(
        fileTree(repo.resolve("app/src/design/icons/svg")) { include("*.svg") },
        fileTree(repo.resolve("mobile/icons")) { include("*.svg") },
    )
    // Only what the system itself draws: notifications and shortcuts.
    drawables = listOf("pause", "resume", "status-error", "add-url", "clipboard", "globe", "send", "download", "play", "check", "close", "wifi")
}

/** The sounds of Prism on the PC and the list of licences: one source for all the apps. */
abstract class Carried @Inject constructor(private val files: FileSystemOperations) : DefaultTask() {
    @get:InputFiles @get:PathSensitive(PathSensitivity.NAME_ONLY) abstract val sounds: ConfigurableFileCollection
    @get:InputFile @get:PathSensitive(PathSensitivity.NAME_ONLY) abstract val licences: RegularFileProperty
    @get:OutputDirectory abstract val out: DirectoryProperty

    @TaskAction
    fun run() {
        files.sync {
            into(out)
            from(sounds) { into("sounds") }
            from(licences)
        }
    }
}

val carried = tasks.register<Carried>("carriedFiles") {
    group = "prism"
    description = "Puts the sounds and the licences of other people's parts into the app."
    sounds.from(fileTree(repo.resolve("app/public/sounds")) { include("*.wav") })
    licences = repo.resolve("mobile/licences.json")
}

androidComponents {
    onVariants { v ->
        v.sources.jniLibs?.addGeneratedSourceDirectory(core) { it.libs }
        v.sources.kotlin?.addGeneratedSourceDirectory(core) { it.bindings }
        v.sources.kotlin?.addGeneratedSourceDirectory(icons) { it.kotlin }
        v.sources.res?.addGeneratedSourceDirectory(icons) { it.res }
        v.sources.assets?.addGeneratedSourceDirectory(texts) { it.out }
        v.sources.assets?.addGeneratedSourceDirectory(carried) { it.out }
    }
}

// ----- the certificate check of the system, for the core -------------------------------------

/** The Kotlin half must have exactly the version of the Rust half in `Cargo.lock`. */
abstract class LockedVersion : ValueSource<String, LockedVersion.Params> {
    interface Params : ValueSourceParameters {
        val lock: RegularFileProperty
        val crate: Property<String>
    }

    override fun obtain(): String {
        val name = "name = \"${parameters.crate.get()}\""
        return parameters.lock.get().asFile.readLines()
            .dropWhile { it.trim() != name }.drop(1).firstOrNull()
            ?.substringAfter('"', "")?.substringBefore('"')?.takeIf { it.isNotEmpty() }
            ?: error("${parameters.crate.get()} isn't in Cargo.lock")
    }
}

val verifierVersion = providers.of(LockedVersion::class) {
    parameters.lock = repo.resolve("Cargo.lock")
    parameters.crate = "rustls-platform-verifier-android"
}

configurations.configureEach {
    resolutionStrategy.eachDependency {
        if (requested.group == "org.rustls") {
            useVersion(verifierVersion.get())
            because("it must match the Rust half in Cargo.lock")
        }
    }
}

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.foundation)
    implementation(libs.compose.material3)
    implementation(libs.compose.ui.tooling.preview)
    debugImplementation(libs.compose.ui.tooling)

    implementation(libs.core.ktx)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.runtime.compose)
    implementation(libs.lifecycle.viewmodel.compose)
    implementation(libs.lifecycle.process)
    implementation(libs.coroutines.android)
    implementation(libs.splashscreen)
    implementation(libs.window)
    implementation(libs.webkit)
    implementation(libs.media3.exoplayer)
    implementation(libs.media3.exoplayer.hls)
    implementation(libs.media3.exoplayer.dash)
    implementation(libs.media3.session)
    implementation(libs.media3.ui.compose)
    implementation(libs.coil.compose)
    implementation(libs.coil.network.okhttp)
    implementation(libs.coil.video)
    implementation(libs.profileinstaller)

    implementation(libs.jna) { artifact { type = "aar" } }
    implementation(libs.rustls.platform.verifier)

    testImplementation(libs.junit)
    testImplementation(libs.json)
    testImplementation(libs.coroutines.test)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.androidx.test.runner)
    androidTestImplementation(libs.androidx.test.junit)
    androidTestImplementation(libs.uiautomator)
    androidTestImplementation(libs.compose.ui.test.junit4)
    debugImplementation(libs.compose.ui.test.manifest)
}
