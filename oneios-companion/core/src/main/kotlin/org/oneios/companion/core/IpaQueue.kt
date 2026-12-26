package org.oneios.companion.core

/**
 * The Android side of "install an IPA at the next iOS boot". Contract with `oneios_inbox.c` (iOS):
 * a file is copied to `NAME.ipa.part`, renamed to `NAME.ipa` when complete, optionally with `NAME.opts` holding the word
 * `strip-encrypted-plugins`. The watcher installs it once and moves it to `done/` or `failed/` with `NAME.ipa.json`.
 */
object IpaQueue {
    const val STRIP_WORD = "strip-encrypted-plugins"

    /** A name ending in this asks the iOS inbox for a User install (`oneios_inbox.c`, `read_flags`); no sidecar needed. */
    const val USER_SUFFIX = ".user.ipa"
    private val SAFE = Regex("[^A-Za-z0-9._-]")

    /** A file name the inbox accepts: ASCII letters, digits, `.`, `_`, `-`; ends in `.ipa`; no leading dot; at most 96 chars. */
    fun safeName(original: String): String {
        var base = original.substringAfterLast('/').substringAfterLast('\\')
        if (base.endsWith(".ipa", ignoreCase = true)) base = base.dropLast(4)
        base = SAFE.replace(base, "_").trimStart('.', '_').ifEmpty { "app" }
        if (base.length > 92) base = base.take(92)
        return "$base.ipa"
    }

    fun isUser(name: String): Boolean = name.endsWith(USER_SUFFIX)

    /** [name] as a User-install request: `x.ipa` -> `x.user.ipa` (already one: unchanged). Still a name [safeName] accepts. */
    fun asUserName(name: String): String = if (isUser(name)) name else name.removeSuffix(".ipa") + USER_SUFFIX

    /** Distinct name inside [taken] (names already queued): `x.ipa`, `x-2.ipa`, ... A User name keeps its suffix: `x-2.user.ipa`. */
    fun uniqueName(name: String, taken: Set<String>): String {
        if (name !in taken) return name
        val suffix = if (isUser(name)) USER_SUFFIX else ".ipa"
        val base = name.removeSuffix(suffix)
        var n = 2
        while ("$base-$n$suffix" in taken) n++
        return "$base-$n$suffix"
    }

    /** Copy [source] (any readable path, e.g. the app's cache copy of the picked file) into the Android-side staging dir. */
    fun stageScript(source: String, name: String, strip: Boolean): RootScript {
        require(name == safeName(name)) { "unsafe inbox name $name" }
        val dir = Shell.quote(Paths.IPA_STAGING)
        val dst = Shell.quote("${Paths.IPA_STAGING}/$name")
        val part = Shell.quote("${Paths.IPA_STAGING}/$name.part")
        val opts = Shell.quote("${Paths.IPA_STAGING}/${name.removeSuffix(".ipa")}.opts")
        return RootScript(buildString {
            append("umask 077\nmkdir -p $dir || exit 2\n")
            append("cp ${Shell.quote(source)} $part || { rm -f $part; exit 2; }\n")
            if (strip) append("printf '%s\\n' $STRIP_WORD > $opts\n")
            append("mv $part $dst\n")
        })
    }

    /** Lists what is waiting (names, sizes) and what the iOS side has already filed, if the guest inbox is reachable from Android. */
    fun listScript(): RootScript = RootScript("ls -l ${Shell.quote(Paths.IPA_STAGING)} 2>/dev/null || true\n")

    fun removeScript(name: String): RootScript {
        require(name == safeName(name))
        return RootScript("rm -f ${Shell.quote("${Paths.IPA_STAGING}/$name")} ${Shell.quote("${Paths.IPA_STAGING}/${name.removeSuffix(".ipa")}.opts")}\n")
    }

    /** `@@RESULT guest <dir>` when the native engine's iOS data is on this phone. Read only. */
    fun guestDirScript(): RootScript = RootScript(
        "# GUEST_DIR\nD=${Shell.quote(Paths.GUEST_ONEIOS)}\n[ -d \"\$D\" ] && [ ! -L \"\$D\" ] && echo \"@@RESULT guest \$D\"\ntrue\n"
    )

    enum class Support { YES, NO, NOT_SET_UP }

    /** Whether the installer inside iOS picks up waiting apps: only builds that do carry the folder's name. Read only. */
    fun supportScript(): RootScript = RootScript(
        "# IPA_SUPPORT\nD=${Shell.quote(Paths.GUEST_ONEIOS)}\n[ -d \"\$D\" ] || { echo '@@RESULT ipa-support NOT_SET_UP'; exit 0; }\n" +
            "for f in \"\$D/native-sapd/oneios-ipa\" \"\$D/sapd/bin/oneios-ipa\"; do\n" +
            "  [ -f \"\$f\" ] && grep -q ipa-inbox \"\$f\" && { echo '@@RESULT ipa-support YES'; exit 0; }\ndone\necho '@@RESULT ipa-support NO'\n"
    )

    /** Null when the script gave no answer (no root). */
    fun parseSupport(output: String): Support? {
        val word = output.lineSequence().firstOrNull { it.startsWith("@@RESULT ipa-support ") }?.substringAfterLast(' ')?.trim()
        return Support.entries.firstOrNull { it.name == word }
    }

    /** Move every `*.ipa` (and `*.opts`) from staging into `<guestOneiosDir>/ipa-inbox`, the same rename-when-complete way. */
    fun deliverScript(guestOneiosDir: String): RootScript {
        require(guestOneiosDir.startsWith("${Paths.STAGE}/") && !guestOneiosDir.contains("..") && guestOneiosDir.none { it == '\n' || it == '\'' })
        val inbox = Shell.quote("$guestOneiosDir/ipa-inbox")
        val stg = Shell.quote(Paths.IPA_STAGING)
        return RootScript(
            "umask 077\nmkdir -p $inbox || exit 2\n" +
                "for f in $stg/*.opts; do [ -f \"\$f\" ] && mv \"\$f\" $inbox/; done\n" +
                "for f in $stg/*.ipa; do [ -f \"\$f\" ] || continue; b=\${f##*/}; cp \"\$f\" $inbox/\"\$b.part\" && mv $inbox/\"\$b.part\" $inbox/\"\$b\" && rm -f \"\$f\"; done\n"
        )
    }

    data class Result(val name: String, val ok: Boolean, val error: String, val at: Long)

    /** Parses the one-line JSON `oneios_inbox_write_result` writes: {"name":"..","ok":true,"error":"..","at":123}. Null when it does not fit. */
    fun parseResult(json: String): Result? {
        fun str(key: String): String? {
            val m = Regex("\"$key\":\"((?:[^\"\\\\]|\\\\.)*)\"").find(json) ?: return null
            return unescape(m.groupValues[1])
        }
        val name = str("name") ?: return null
        val ok = Regex("\"ok\":(true|false)").find(json)?.groupValues?.get(1) ?: return null
        val at = Regex("\"at\":(-?\\d+)").find(json)?.groupValues?.get(1)?.toLongOrNull() ?: return null
        return Result(name, ok == "true", str("error") ?: "", at)
    }

    private fun unescape(s: String): String {
        val sb = StringBuilder(); var i = 0
        while (i < s.length) {
            val c = s[i]
            if (c == '\\' && i + 1 < s.length) {
                when (val n = s[i + 1]) {
                    'n' -> sb.append('\n'); 't' -> sb.append('\t'); 'r' -> sb.append('\r')
                    'u' -> if (i + 5 < s.length) { sb.append(s.substring(i + 2, i + 6).toInt(16).toChar()); i += 4 } else sb.append(n)
                    else -> sb.append(n)
                }
                i += 2
            } else { sb.append(c); i++ }
        }
        return sb.toString()
    }
}
