import java.util.Properties

plugins {
    id("com.android.application")
}

// Release signing: android/keystore.properties (not in git) pointing at a local keystore.
val ksProps = Properties()
val ksFile = rootProject.file("keystore.properties")
if (ksFile.exists()) ksFile.inputStream().use { ksProps.load(it) }

android {
    namespace = "com.erdevirlabs.yansi"
    compileSdk = 36

    defaultConfig {
        applicationId = "com.erdevirlabs.yansi"
        minSdk = 26
        targetSdk = 36
        versionCode = 12
        versionName = "1.1.0"
        ndk { abiFilters += listOf("arm64-v8a", "armeabi-v7a", "x86_64") }
    }

    signingConfigs {
        create("release") {
            if (ksFile.exists()) {
                storeFile = file(ksProps.getProperty("storeFile"))
                storePassword = ksProps.getProperty("storePassword")
                keyAlias = ksProps.getProperty("keyAlias")
                keyPassword = ksProps.getProperty("keyPassword")
            }
            // v1 too: some phones' installers reject v2-only APKs as "invalid".
            enableV1Signing = true
            enableV2Signing = true
            enableV3Signing = true
        }
    }

    // github: APK on GitHub Releases, updates itself from there.
    // play: Google Play build (Play in-app updates + review + billing, no self-update code).
    flavorDimensions += "dist"
    productFlavors {
        create("github") { dimension = "dist" }
        create("play") { dimension = "dist" }
    }

    buildFeatures { buildConfig = true }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = if (ksFile.exists()) signingConfigs.getByName("release") else signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    // Reads pairing QR codes (plain Java, Apache 2.0).
    implementation("com.google.zxing:core:3.5.3")
    "playImplementation"("com.google.android.play:app-update:2.1.0")
    "playImplementation"("com.google.android.play:review:2.0.2")
    "playImplementation"("com.android.billingclient:billing:8.0.0")
}
