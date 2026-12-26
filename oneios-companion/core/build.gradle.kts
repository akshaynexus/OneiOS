// Pure Kotlin/JVM: every script the app runs as root is built here, and every decision the Switch screen
// makes. No Android classes, so it is tested on the JVM:  ./gradlew :core:selfTest :core:flowTest
plugins {
    alias(libs.plugins.kotlin.jvm)
}

kotlin {
    jvmToolchain(libs.versions.jvmToolchain.get().toInt())
}

// Dependency-free tests (no JUnit): they print "ok:" / "FAIL:" lines and exit 1 on any failure.
tasks.register<JavaExec>("selfTest") {
    group = "verification"
    classpath = sourceSets["main"].runtimeClasspath
    mainClass.set("org.oneios.companion.core.SelfTestKt")
}
tasks.register<JavaExec>("flowTest") {
    group = "verification"
    classpath = sourceSets["main"].runtimeClasspath
    mainClass.set("org.oneios.companion.core.FlowTestKt")
}
tasks.register<JavaExec>("setupTest") {
    group = "verification"
    classpath = sourceSets["main"].runtimeClasspath
    mainClass.set("org.oneios.companion.core.SetupTestKt")
}
