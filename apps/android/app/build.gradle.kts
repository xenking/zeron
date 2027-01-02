import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.compose.compiler)
}

val ndkOverride = providers.environmentVariable("ANDROID_NDK_HOME").orNull
val ndkRevision = ndkOverride?.let { root ->
    val metadata = file(root).resolve("source.properties")
    require(metadata.isFile) { "ANDROID_NDK_HOME does not point to an installed NDK" }
    metadata.reader().use { reader ->
        Properties().apply { load(reader) }.getProperty("Pkg.Revision").trim()
    }
} ?: "29.0.14206865"
val repoRoot = rootProject.projectDir.resolve("../..").canonicalFile
val coreOut = repoRoot.resolve("target/android-core")
val iconsOut = layout.buildDirectory.dir("generated/zeron-icons")
val requestedAbis = (System.getenv("ZERON_ANDROID_ABIS") ?: "arm64-v8a x86_64").split(" ").filter { it.isNotBlank() }
require(requestedAbis.isNotEmpty() && requestedAbis.all { it in setOf("arm64-v8a", "x86_64") })
val skipCore = providers.gradleProperty("zeronSkipCore").isPresent

val jcodeManifest = repoRoot.resolve("apps/zgx/astra/Cargo.toml").readText()
val workspaceVersion = Regex("(?m)^version = \"([^\"]+)\"")
    .find(jcodeManifest)?.groupValues?.get(1) ?: error("Missing Jcode version")
val buildNumber = providers.gradleProperty("zeronVersionCode").orNull?.toInt()
    ?: Regex("(?m)^build = ([0-9]+)$").find(jcodeManifest)?.groupValues?.get(1)?.toInt()
    ?: error("Missing Jcode build number")

val releaseKeystore = System.getenv("ZERON_ANDROID_KEYSTORE")?.also {
    require(file(it).isFile) { "ZERON_ANDROID_KEYSTORE must point to a release keystore" }
    for (key in listOf("ZERON_ANDROID_KEYSTORE_PASSWORD", "ZERON_ANDROID_KEY_ALIAS", "ZERON_ANDROID_KEY_PASSWORD")) {
        require(!System.getenv(key).isNullOrBlank()) { "Missing $key for release signing" }
    }
}

val buildCore by tasks.registering(Exec::class) {
    description = "Builds crates/mobile for Android and generates Kotlin bindings."
    val ndk = System.getenv("ANDROID_NDK_HOME")
        ?: androidComponents.sdkComponents.sdkDirectory.get().dir("ndk/$ndkRevision").asFile.path
    val libs = coreOut.resolve("jniLibs")
    val skip = skipCore
    val abis = requestedAbis
    val bindings = coreOut.resolve("kotlin/uniffi/zeron_core/zeron_core.kt")
    workingDir = repoRoot
    commandLine("bash", "scripts/android/build-core.sh", coreOut.path)
    environment("ANDROID_NDK_HOME", ndk)
    onlyIf {
        !skip || !bindings.isFile || !bindings.readText().contains("`relayOnly`: kotlin.Boolean") ||
            abis.any { !libs.resolve("$it/libzeron_mobile.so").isFile || !libs.resolve("$it/libc++_shared.so").isFile }
    }
}

val genIcons by tasks.registering(Exec::class) {
    description = "Rasterizes the shared transcript icons."
    val out = iconsOut.get().asFile
    inputs.dir(repoRoot.resolve("apps/ios/Zeron/Assets.xcassets"))
    inputs.dir(repoRoot.resolve("assets/icons"))
    inputs.dir(repoRoot.resolve("apps/android/icons"))
    inputs.file(repoRoot.resolve("scripts/android/svg2vd.py"))
    outputs.dir(out)
    commandLine("bash", repoRoot.resolve("scripts/android/gen-icons.sh").path, out.resolve("assets/icons").path, out.resolve("res").path)
}

android {
    namespace = "sh.zeron.android"
    compileSdk = 37
    ndkVersion = ndkRevision
    if (ndkOverride != null) ndkPath = ndkOverride

    defaultConfig {
        applicationId = "sh.zeron.android.jcode"
        minSdk = 29
        targetSdk = 37
        versionCode = buildNumber
        versionName = workspaceVersion
        ndk { abiFilters += requestedAbis }
    }

    signingConfigs {
        if (releaseKeystore != null) {
            create("zeron") {
                storeFile = file(releaseKeystore)
                storePassword = System.getenv("ZERON_ANDROID_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("ZERON_ANDROID_KEY_ALIAS")
                keyPassword = System.getenv("ZERON_ANDROID_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("zeron")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures { compose = true }

    sourceSets["main"].apply {
        kotlin.directories.add(coreOut.resolve("kotlin").path)
        jniLibs.directories.add(coreOut.resolve("jniLibs").path)
        assets.directories.add(repoRoot.resolve("apps/ios/Zeron/Fonts").path)
        assets.directories.add(iconsOut.get().asFile.resolve("assets").path)
        res.directories.add(iconsOut.get().asFile.resolve("res").path)
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
            // cargo-ndk also stages these standalone cdylibs. The mobile core
            // links their Rust libraries statically.
            excludes += setOf("**/libiroh.so", "**/libiroh_relay.so")
        }
        dex { useLegacyPackaging = true }
    }
}

tasks.named("preBuild") { dependsOn(buildCore, genIcons) }

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.core.splashscreen)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.navigation.compose)
    implementation(libs.androidx.browser)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.ui.graphics)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.compose.foundation)
    implementation(libs.compose.material3)
    implementation(libs.kotlinx.coroutines.android)
    implementation("${libs.jna.get()}@aar")
    implementation(libs.webrtc)
    debugImplementation(libs.compose.ui.tooling)
    testImplementation(libs.junit)
}

kotlin {
    compilerOptions {
        optIn.addAll(
            "androidx.compose.material3.ExperimentalMaterial3Api",
            "androidx.compose.material3.ExperimentalMaterial3ExpressiveApi",
        )
    }
}
