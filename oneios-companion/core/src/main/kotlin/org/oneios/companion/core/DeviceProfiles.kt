package org.oneios.companion.core

data class DeviceProfile(val id: String, val title: String, val models: List<String>, val recommended: Map<String, String>, val notes: List<String>)

object DeviceProfiles {
    /** The S22 Ultra known-good config, in file order. */
    val S22U_KNOWN_GOOD: Map<String, String> = linkedMapOf(
        "gpu" to "auto", "panel-fallback" to "1440x3088@120", "display-hz" to "120", "session-mode" to "takeover", "pen" to "off",
        "cpu-fast-first" to "1", "cpu-pin-core-ctl" to "1", "sensors-hz" to "20",
        "display-ack" to "send", "gpu-level" to "hold", "gpu-anim-hold-ms" to "1200", "cpu-ui-hold-ms" to "250",
        "ram-session-reserve" to "2048M", "thermal-cap-uclamp-max" to "640", "thermal-cap-dwell-ms" to "30000",
        "display" to "drm",
        "boot-args-add" to "oneios-data-wait=1200 oneios-disable-jobs-add=com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd oneios-malloc-reclaim=backboardd,SpringBoard oneios-icons-generation=8 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-fault-around=8",
        "oneios-disable-jobs-add" to "com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd",
    )

    val s22u = DeviceProfile(
        "s22u", "Galaxy S22 Ultra", listOf("SM-S908U1", "SM-S908U", "SM-S908B", "SM-S908E"), S22U_KNOWN_GOOD,
        listOf(
            "udmabuf module and the big-core hold reset on every reboot (s22u-udmabuf-load.sh, s22u-cores.sh).",
            "Audio uses the legacy mixer stream (ONEIOS_AUDIO_MMAP=off) and the torch the camera helper (ONEIOS_TORCH_BACKEND=helper): set in the host row, not here.",
        ),
    )
    val generic = DeviceProfile("generic", "Other device", emptyList(), emptyMap(), listOf("No tuning of its own: the runtime's defaults apply."))

    val all = listOf(s22u, generic)
    fun forModel(model: String): DeviceProfile = all.firstOrNull { p -> p.models.any { it.equals(model, ignoreCase = true) } } ?: generic
}
