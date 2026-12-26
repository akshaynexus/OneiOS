package org.oneios.companion.core

/** Read-only checks and small helpers; none of them changes anything on the phone. */
object Preflight {
    /** `@@RESULT uid 0` when su really gives root. */
    fun root(): RootScript = RootScript("echo \"@@RESULT uid \$(id -u)\"\n")

    /** The staged runtime: the root script must be there. The config is optional: OneiOS writes it with the first changed setting. */
    fun stage(): RootScript {
        val script = Shell.quote("${Paths.STAGE}/${Paths.ROOT_SCRIPT}")
        return RootScript(
            "[ -f $script ] || { echo \"@@REFUSED ${Paths.ROOT_SCRIPT} not found in ${Paths.STAGE}: set up iOS in this app first\"; exit 3; }\n" +
                "echo \"@@RESULT stage ok\"\n"
        )
    }

    fun switchLogTail(lines: Int = 200): RootScript {
        require(lines in 1..2000)
        return RootScript("tail -n $lines ${Shell.quote("${Paths.STAGE}/${Paths.SWITCH_LOG}")} 2>/dev/null || echo \"(no switch.log)\"\n")
    }

    /**
     * The argument for `su -c`: the whole script as ONE quoted word to `sh -c`, with stdin closed by the caller. A script read from stdin
     * could have a command inside it eat the rest of the script; as one argument that cannot happen. (Scripts are small: far under the
     * 128 KiB limit of one argument.)
     */
    fun suCommand(script: RootScript): String {
        require(script.text.length < 100_000) { "script too large for one su argument" }
        require(!script.text.contains('\u0000')) { "NUL in script" }
        return "sh -c " + Shell.quote(script.text)
    }
}

/** A `.ipa` waiting in the Android-side staging dir, as `ls -l` shows it. */
data class QueuedIpa(val name: String, val sizeBytes: Long, val stripEncryptedPlugins: Boolean) {
    /** Queued as a User install (the `.user.ipa` name; see [IpaQueue.USER_SUFFIX]). */
    val asUser: Boolean get() = IpaQueue.isUser(name)
}

object IpaListing {
    /** Parses `ls -l` output of [Paths.IPA_STAGING] (Android's toybox): `-rw------- 1 root root 123 2026-12-18 05:28 name.ipa`. */
    fun parse(ls: String): List<QueuedIpa> {
        data class Row(val name: String, val size: Long)
        val rows = ls.lines().mapNotNull { l ->
            val t = l.trim().split(Regex("\\s+"))
            // Exactly 8 columns (Android's toybox): a name with a space makes 9 and is ignored, never misread as its last word.
            if (t.size != 8 || !t[0].startsWith("-")) null else t[4].toLongOrNull()?.let { Row(t[7], it) }
        }
        val names = rows.map { it.name }.toSet()
        return rows.filter { it.name.endsWith(".ipa") && it.name == IpaQueue.safeName(it.name) }
            .map { QueuedIpa(it.name, it.size, "${it.name.removeSuffix(".ipa")}.opts" in names) }
    }
}

/** One row of the Flags screen. [value] is null for a known flag the file does not set. */
data class FlagRow(val name: String, val value: String?, val group: String, val help: String, val known: Boolean, val profileValue: String?) {
    val differsFromProfile: Boolean get() = profileValue != null && value != profileValue
}

object FlagRows {
    /** The file's keys in file order, then the known flags it does not set. */
    fun build(current: FlagSet, profile: DeviceProfile): List<FlagRow> {
        fun row(name: String, value: String?): FlagRow {
            val k = FlagCatalog.byName[name]
            return FlagRow(name, value, k?.group ?: "Other", k?.help ?: "not in the app's catalog", k != null, profile.recommended[name])
        }
        val set = current.entries.map { (k, v) -> row(k, v) }
        val missing = FlagCatalog.known.filter { it.name !in current.entries }.map { row(it.name, null) }
        return set + missing
    }
}
