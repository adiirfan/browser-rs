plugins {
    alias(libs.plugins.android.application)
}

android {
    namespace = "dev.jellyholo.browser"
    compileSdk = 36

    defaultConfig {
        applicationId = "dev.jellyholo.browser"
        minSdk = 26
        targetSdk = 36
        versionCode = 17
        versionName = "2.1.5"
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
    // Certificate verifier JNI companion required by libjellytorrent.so (rustls-platform-verifier-android 0.2.0)
    implementation("org.rustls:rustls-platform-verifier:0.2.0")
    implementation("org.jetbrains.kotlin:kotlin-stdlib:2.1.10")
    // AndroidX WebKit Multi-Profile API for true cookie/storage isolation in Private/Incognito tabs
    implementation("androidx.webkit:webkit:1.12.1")
}
