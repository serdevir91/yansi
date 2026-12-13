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
        versionCode = 3
        versionName = "0.3.0"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }

    signingConfigs {
        create("release") {
            if (ksFile.exists()) {
                storeFile = file(ksProps.getProperty("storeFile"))
                storePassword = ksProps.getProperty("storePassword")
                keyAlias = ksProps.getProperty("keyAlias")
                keyPassword = ksProps.getProperty("keyPassword")
            }
        }
    }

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
