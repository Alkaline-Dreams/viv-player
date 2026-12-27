plugins {
    id("com.android.application")
}

// Locate the `gpui-mobile` crate source directory so Gradle compiles its Java
// helpers (`GpuiActivity`, `GpuiPathPicker`, `GpuiPermissionActivity`).
// `build-android.ps1` passes `-PgpuiMobileDir=...`; otherwise fall back to Cargo's git checkout.
fun resolveGpuiMobileSrc(): File? {
    val explicit = findProperty("gpuiMobileDir") as String?
    if (!explicit.isNullOrBlank()) {
        val dir = File(explicit, "src")
        if (dir.isDirectory) return dir
    }
    val cargoHome = System.getenv("CARGO_HOME")?.let(::File)
        ?: File(System.getProperty("user.home"), ".cargo")
    val checkouts = File(cargoHome, "git/checkouts")
    val matches = checkouts.listFiles { f -> f.isDirectory && f.name.startsWith("gpui-mobile-") }
        ?.flatMap { repo -> repo.listFiles { f -> f.isDirectory }?.toList().orEmpty() }
        ?.map { File(it, "src") }
        ?.filter { File(it, "android/java").isDirectory }
        .orEmpty()
    return matches.maxByOrNull { it.lastModified() }
}

// The same version as the Windows app. Android takes only updates with a higher code.
val playerVersion: String = Regex("(?m)^version = \"(.+)\"")
    .find(File(rootDir.parentFile, "Cargo.toml").readText())!!.groupValues[1]
val playerVersionCode: Int = playerVersion.split(".").map { it.toInt() }
    .let { (major, minor, patch) -> major * 10_000 + minor * 100 + patch }

android {
    namespace = "systems.alkaline.vivplayer"
    compileSdk = 34

    defaultConfig {
        applicationId = "systems.alkaline.vivplayer"
        minSdk = 26 // Vulkan 1.0 + Android O audio/notification channels
        targetSdk = 34
        versionCode = playerVersionCode
        versionName = playerVersion

        ndk {
            val abiFilter = (findProperty("abiFilter") as String?)?.takeIf { it.isNotBlank() } ?: "arm64-v8a"
            abiFilters += abiFilter.split(",").map { it.trim() }.filter { it.isNotEmpty() }
        }

        manifestPlaceholders["nativeLibraryName"] = "viv_player_lib"
    }

    buildTypes {
        release {
            // Android's test key. build-android.ps1 signs it again with the real one.
            signingConfig = signingConfigs.getByName("debug")
            isMinifyEnabled = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
        }
        debug {
            isDebuggable = true
            isJniDebuggable = true
        }
    }

    externalNativeBuild {
        // Native Rust library is built with cargo-ndk into src/main/jniLibs.
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    sourceSets {
        getByName("main") {
            jniLibs.directories.add("src/main/jniLibs")

            val gpuiMobileSrc = resolveGpuiMobileSrc()
            if (gpuiMobileSrc != null) {
                java.directories.add(File(gpuiMobileSrc, "android/java").path)
                val enabledPackages = listOf(
                    "clipboard",
                    "file_selector",
                    "permission_handler",
                    "url_launcher"
                )
                for (pkg in enabledPackages) {
                    val pkgJava = File(gpuiMobileSrc, "packages/$pkg/java")
                    if (pkgJava.isDirectory) {
                        java.directories.add(pkgJava.path)
                    }
                }
            } else {
                logger.warn("gpui-mobile source directory not found. Run build-android.ps1 or pass -PgpuiMobileDir=<path>.")
            }
        }
    }

    packaging {
        jniLibs {
            keepDebugSymbols += listOf(
                "*/arm64-v8a/libviv_player_lib.so",
                "*/armeabi-v7a/libviv_player_lib.so",
                "*/x86_64/libviv_player_lib.so"
            )
            excludes += listOf("**/libgpui_mobile.so")
        }
    }

    lint {
        abortOnError = false
        checkReleaseBuilds = false
    }
}

dependencies {
    implementation("androidx.core:core:1.12.0")
    implementation("androidx.core:core-splashscreen:1.0.1")
}
