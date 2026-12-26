// Same Kotlin for every module (as OneOS's app-android): declaring the Kotlin JVM plugin here puts
// KGP on the shared build classpath, so AGP's built-in Kotlin compiles the app with the same version.
plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.jvm) apply false
}
