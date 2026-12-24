plugins {
    id("com.android.application")
}

val repository = rootDir.parentFile
val api = 28
val abis = (property("meritax.abis") as String).split(",")
val rustOutput = layout.buildDirectory.dir("rust")

// The same version as the desktop app.
val appVersion = Regex("""(?m)^version = "(\d+)\.(\d+)\.(\d+)"""")
    .find(repository.resolve("Cargo.toml").readText())!!.groupValues.drop(1).map(String::toInt)

// Without these the app is signed with this computer's own debug key. Android only installs an
// update that has the same key as the installed app.
val keystore: String? = System.getenv("MERITAX_KEYSTORE")

android {
    namespace = "io.github.jonasbo.meritax"
    compileSdk = 36
    // Skia comes ready-made from this version; an older one builds an app that does not start
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "io.github.jonasbo.meritax"
        minSdk = api
        targetSdk = 36
        versionName = appVersion.joinToString(".")
        versionCode = appVersion.fold(0) { code, part -> code * 1000 + part }
    }
    signingConfigs {
        if (!keystore.isNullOrEmpty()) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("MERITAX_KEYSTORE_PASSWORD")
                keyAlias = "meritax"
                keyPassword = System.getenv("MERITAX_KEYSTORE_PASSWORD")
            }
        }
    }
    buildTypes {
        release {
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs["debug"]
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    sourceSets["main"].jniLibs.srcDir(rustOutput)
}

val buildRust by tasks.registering(Exec::class) {
    description = "Builds the Rust library that the app starts."
    workingDir = repository
    // otherwise a processor type built earlier stays in the app
    doFirst { delete(rustOutput) }
    environment("ANDROID_HOME", android.sdkDirectory)
    environment("ANDROID_NDK_HOME", android.ndkDirectory)
    environment("ANDROID_NDK_ROOT", android.ndkDirectory)
    // Slint's build looks for this; cargo-ndk points it to the oldest version supported instead
    environment("ANDROID_JAR", android.sdkDirectory.resolve("platforms/android-36/android.jar"))
    commandLine(
        listOf("cargo", "ndk", "-P", "$api", "-o", rustOutput.get().asFile.path) +
            abis.flatMap { listOf("-t", it) } +
            listOf("build", "--release", "--locked", "-p", "meritax-android")
    )
}

tasks.named("preBuild") { dependsOn(buildRust) }
