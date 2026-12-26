package org.oneios.companion.core

/** `config/xnuhost.conf`: one `key=value` per line, `#` comments. Parsed strictly per line; unknown keys are kept as they are. */
class FlagSet private constructor(private val map: LinkedHashMap<String, String>, private val header: List<String>) {
    val entries: Map<String, String> get() = map
    operator fun get(key: String): String? = map[key]

    fun with(key: String, value: String): FlagSet {
        requireName(key); requireValue(value)
        val m = LinkedHashMap(map); m[key] = value
        return FlagSet(m, header)
    }
    fun without(key: String): FlagSet { val m = LinkedHashMap(map); m.remove(key); return FlagSet(m, header) }
    fun render(): String = (header + map.map { "${it.key}=${it.value}" }).joinToString("\n") + "\n"

    /** What differs from [other] (keys added, removed or changed), for the "apply" confirmation. */
    fun diff(other: FlagSet): List<String> {
        val out = ArrayList<String>()
        for ((k, v) in other.map) when {
            k !in map -> out += "+ $k=$v"
            map[k] != v -> out += "~ $k: ${map[k]} -> $v"
        }
        for (k in map.keys) if (k !in other.map) out += "- $k=${map[k]}"
        return out
    }

    companion object {
        private val NAME = Regex("^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")
        fun requireName(k: String) = require(NAME.matches(k)) { "not a switch name: $k" }
        fun requireValue(v: String) = require(v.none { it == '\n' || it == '\r' || it == '\u0000' }) { "value has a line break" }

        fun parse(text: String): FlagSet {
            val m = LinkedHashMap<String, String>()
            val header = ArrayList<String>()
            for (raw in text.lines()) {
                val line = raw.trimEnd('\r')
                if (line.isBlank()) continue
                if (line.startsWith("#")) { if (m.isEmpty()) header += line; continue }
                val i = line.indexOf('=')
                if (i <= 0) continue
                m[line.substring(0, i).trim()] = line.substring(i + 1)
            }
            return FlagSet(m, header)
        }
        fun empty() = FlagSet(LinkedHashMap(), emptyList())
    }
}

/** One known switch, for the Flags tab's descriptions. The runtime's own catalog (root `conf load`) is the authority when present. */
data class KnownFlag(val name: String, val group: String, val help: String, val s22uValue: String? = null)

object FlagCatalog {
    /** The working S22 Ultra config and the other known settings. Descriptions are short; they are not the runtime's. */
    val known: List<KnownFlag> = listOf(
        KnownFlag("engine", "Engine", "xnu = real Apple XNU, ikernel = the alternate engine (needs display=drm)", null),
        KnownFlag("display", "Display", "drm: xnuhost is DRM master and SurfaceFlinger stops (fixed the 20-30 s UI lag on the S22U)", "drm"),
        KnownFlag("display-hz", "Display", "refresh rate", "120"),
        KnownFlag("display-ack", "Display", "how frames are acknowledged to the panel", "send"),
        KnownFlag("panel-fallback", "Display", "panel mode when the panel cannot be read", "1440x3088@120"),
        KnownFlag("session-mode", "Session", "takeover stops Android's graphics; hosted runs beside it", "takeover"),
        KnownFlag("gpu", "GPU", "GPU selection", "auto"),
        KnownFlag("gpu-level", "GPU", "GPU power level policy", "hold"),
        KnownFlag("gpu-anim-hold-ms", "GPU", "keep GPU clocks up this long after an animation", "1200"),
        KnownFlag("cpu-fast-first", "CPU", "start on fast cores", "1"),
        KnownFlag("cpu-pin-core-ctl", "CPU", "hold the big cores (resets on reboot: s22u-cores.sh)", "1"),
        KnownFlag("cpu-ui-hold-ms", "CPU", "keep CPU clocks up this long after UI input", "250"),
        KnownFlag("sensors-hz", "Sensors", "sensor polling rate", "20"),
        KnownFlag("pen", "Input", "S Pen support", "off"),
        KnownFlag("ram-session-reserve", "Memory", "RAM kept back from the guest", "2048M"),
        KnownFlag("thermal-cap-uclamp-max", "Thermal", "CPU utilisation clamp when hot", "640"),
        KnownFlag("thermal-cap-dwell-ms", "Thermal", "how long before the cap applies", "30000"),
        KnownFlag("ikernel-jailbreak", "Jailbreak", "1 = mount the rootless /var/jb (Procursus, Sileo) in the guest; 0 = off even if a marker is left; tweaks stay a separate switch", "0"),
        KnownFlag("boot-args-add", "Boot", "extra guest boot arguments (prewarm, fault-around, malloc-reclaim, icons generation measured 2026-12-18: drag benchmark 58-61 -> 75-112 frames/s)", "oneios-data-wait=1200 oneios-disable-jobs-add=com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd oneios-malloc-reclaim=backboardd,SpringBoard oneios-icons-generation=8 oneios-prewarm=1 oneios-prewarm-archive=1 oneios-fault-around=8"),
        KnownFlag("oneios-disable-jobs-add", "Boot", "launchd jobs to disable (comma list)",
            "com.apple.PerfPowerServices,com.apple.mediaanalysisd,com.apple.mediaanalysisd.service,com.apple.intelligenceflowd,com.apple.intelligenceplatformd"),
    )
    val byName: Map<String, KnownFlag> = known.associateBy { it.name }

    /** Host-row environment of the S22 Ultra (set in host_device.rs, not in xnuhost.conf); shown read-only. */
    val hostRowEnv: Map<String, String> = linkedMapOf("ONEIOS_AUDIO_MMAP" to "off", "ONEIOS_TORCH_BACKEND" to "helper")
}
