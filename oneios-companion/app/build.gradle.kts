plugins {
    alias(libs.plugins.android.application)
}

android {
    namespace = "org.oneios.companion"
    compileSdk { version = release(37) }

    defaultConfig {
        applicationId = "org.oneios.companion"
        minSdk = 31
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += "arm64-v8a" }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_21
        targetCompatibility = JavaVersion.VERSION_21
    }

    lint {
        // First builds: report, do not stop. Tighten once the app has been run on the phone.
        abortOnError = false
        checkDependencies = false
    }
}

kotlin {
    jvmToolchain(libs.versions.jvmToolchain.get().toInt())
}

// Copied from OneOS app-android/app/build.gradle.kts: the SESL9 libraries supply the AndroidX packages below under the same names.
configurations.configureEach {
    exclude(group = "androidx.core", module = "core")
    exclude(group = "androidx.core", module = "core-ktx")
    exclude(group = "androidx.customview", module = "customview")
    exclude(group = "androidx.coordinatorlayout", module = "coordinatorlayout")
    exclude(group = "androidx.drawerlayout", module = "drawerlayout")
    exclude(group = "androidx.viewpager2", module = "viewpager2")
    exclude(group = "androidx.viewpager", module = "viewpager")
    exclude(group = "androidx.appcompat", module = "appcompat")
    exclude(group = "androidx.fragment", module = "fragment")
    exclude(group = "sesl.androidx.core", module = "core-ktx")
    exclude(group = "androidx.fragment", module = "fragment-ktx")
    exclude(group = "androidx.preference", module = "preference")
    exclude(group = "androidx.recyclerview", module = "recyclerview")
    exclude(group = "androidx.swiperefreshlayout", module = "swiperefreshlayout")
    exclude(group = "androidx.slidingpanelayout", module = "slidingpanelayout")
    exclude(group = "com.google.android.material", module = "material")
}

dependencies {
    implementation(project(":core"))

    implementation(libs.bundles.sesl9)
    implementation(libs.androidx.dynamicanimation)
    implementation(libs.oneui.design) {
        // The design library's optional barcode scanner is unused (same exclusions as OneOS).
        exclude(group = "com.google.android.gms", module = "play-services-mlkit-barcode-scanning")
        exclude(group = "com.google.mlkit", module = "barcode-scanning-common")
    }
    implementation(libs.oneui.icons)
    // The runtime package is a .tar.zst and Android has no zstd reader; the aar carries the native library.
    implementation(libs.zstd.jni.get().let { "${it.module}:${it.version}@aar" })
}
