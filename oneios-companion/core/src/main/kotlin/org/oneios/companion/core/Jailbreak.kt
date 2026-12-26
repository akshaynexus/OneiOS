package org.oneios.companion.core

/**
 * The opt-in rootless jailbreak (`/var/jb`, docs/jailbreak.md). The app only flips the runtime switch in `xnuhost.conf` and
 * reads what is installed; the bootstrap itself is unpacked by `oneios-tool jailbreak install` on the PC. Tweak injection
 * (`ikernel-tweaks`) is a separate gate the app leaves alone.
 */
object Jailbreak {
    const val KEY = "ikernel-jailbreak"
    private const val GUEST_JB = "${Paths.STAGE}/ikernel-root/private/var/jb"

    /** On only for an explicit 1. Anything else (missing, 0) is off. */
    fun isOn(flags: FlagSet): Boolean = flags[KEY]?.trim() == "1"

    /**
     * The wanted set with the switch on or off. Off writes an explicit 0, not a removal: an explicit 0 also beats a leftover
     * `/var/jb/.oneios_jb_enabled` marker in the guest (docs/jailbreak.md, precedence rule 1), a missing key does not.
     */
    fun set(flags: FlagSet, on: Boolean): FlagSet = flags.with(KEY, if (on) "1" else "0")

    /** Read only: what the phone's guest root holds. Prints `jb_dir=0|1 strapped=0|1 sileo=0|1 marker=0|1 safe_mode=0|1`. */
    fun statusScript(): RootScript = RootScript(
        "J=$GUEST_JB\n" +
            "f() { [ -e \"\$1\" ] && echo 1 || echo 0; }\n" +
            "echo \"jb_dir=\$(f \"\$J\") strapped=\$(f \"\$J/.procursus_strapped\") sileo=\$(f \"\$J/Applications/Sileo.app\") " +
            "marker=\$(f \"\$J/.oneios_jb_enabled\") safe_mode=\$(f \"\$J/.oneios_safe_mode\")\"\n"
    )

    data class Installed(val dir: Boolean, val strapped: Boolean, val sileo: Boolean, val marker: Boolean, val safeMode: Boolean) {
        /** The bootstrap is really there (the directory alone may be only the marker's parent). */
        val present: Boolean get() = dir && strapped
        fun summary(): String = when {
            !present -> "Not installed on this phone yet. Install it from the PC: oneios-tool jailbreak install"
            else -> "Installed (/var/jb" + (if (sileo) ", Sileo" else "") + ")" + (if (safeMode) ". Safe Mode is set: SpringBoard crashed with tweaks." else "")
        }
    }

    fun parseStatus(output: String): Installed {
        val kv = output.lineSequence().firstOrNull { it.startsWith("jb_dir=") }
            ?.split(' ')?.mapNotNull { p -> p.split('=', limit = 2).takeIf { it.size == 2 }?.let { it[0] to it[1] } }?.toMap().orEmpty()
        fun b(k: String) = kv[k] == "1"
        return Installed(b("jb_dir"), b("strapped"), b("sileo"), b("marker"), b("safe_mode"))
    }
}
