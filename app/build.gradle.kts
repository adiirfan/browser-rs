plugins {
    alias(libs.plugins.android.application)
}

android {
    namespace = "dev.jellyholo.browser"
    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }

    defaultConfig {
        applicationId = "dev.jellyholo.browser"
        minSdk = 26
        targetSdk = 36
        versionCode = 16
        versionName = "2.1.4"
        ndk { abiFilters += "arm64-v8a" }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro"
            )
            signingConfig = signingConfigs.getByName("debug")
        }
        debug {
            applicationIdSuffix = ".dev"
        }
    }

    packaging {
        // yt-dlp helper programs (libytpython.so, libqjs.so) must be unpacked on install
        jniLibs {
            useLegacyPackaging = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    // Mozilla GeckoView (Firefox Gecko engine, arm64-v8a only)
    implementation("org.mozilla.geckoview:geckoview-arm64-v8a:161.0.20261118180411")
    // Certificate verifier JNI companion required by libjellytorrent.so (rustls-platform-verifier-android 0.2.0)
    implementation("org.rustls:rustls-platform-verifier:0.2.0")
    implementation("org.jetbrains.kotlin:kotlin-stdlib:2.1.10")
}
