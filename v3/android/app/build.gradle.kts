plugins {
    id("com.android.application")
}

android {
    namespace = "app.charon.v3"
    compileSdk = 36
    ndkVersion = "28.2.13676358"

    defaultConfig {
        // v3 keeps its own id until F7, so it never replaces v2 on the phone.
        applicationId = "app.charon.v3"
        minSdk = 24
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += listOf("arm64-v8a") }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

dependencies {
    // Must match what the android-activity crate supports (0.6.1: 4.4.0).
    implementation("androidx.games:games-activity:4.4.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
}
