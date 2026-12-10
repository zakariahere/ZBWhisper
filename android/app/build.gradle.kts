plugins {
    id("com.android.application")
}

android {
    namespace = "lu.zakaria.zbwhisper"
    compileSdk = 36
    buildToolsVersion = "36.1.0"

    defaultConfig {
        // Same identifier as the desktop app.
        applicationId = "lu.zakaria.zbwhisper"
        minSdk = 29
        targetSdk = 36
        versionCode = 9
        versionName = "0.1.8"
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

// No dependencies: the Android framework has everything this app needs (AudioRecord,
// HttpURLConnection, org.json, WindowManager, AccessibilityService).
