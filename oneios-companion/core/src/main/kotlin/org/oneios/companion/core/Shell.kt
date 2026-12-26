package org.oneios.companion.core

/** Where OneOS's root script and the staged runtime live on the phone. */
object Paths {
    const val STAGE = "/data/local/tmp/oneios"
    const val ROOT_SCRIPT = "bin/oneios_root.sh"
    const val SWITCH_LOG = "switch.log"
    /** The OneOS app: only read (its versionCode is a number the root script logs); the companion never needs it to switch. */
    const val ONEOS_APP_ID = "com.fahadali.oneos"
    /** Where the build puts a copy of the fork's oneios_root.sh inside the APK (optional; see StageScripts). */
    const val ROOT_SCRIPT_ASSET = "root/oneios_root.sh"
    const val CONF = "config/xnuhost.conf"
    /** Turnip and Reims shader caches of the takeover session (oneios-tool phone ikernel cold-gpu-cache uses the same). */
    const val GPU_CACHE_BASE = "$STAGE/data/.cache"
    const val GPU_BACKUP_BASE = "$STAGE/gpu-cache-backup"
    /** Android-side staging for IPAs waiting for the next iOS boot. */
    const val IPA_STAGING = "$STAGE/ipa-inbox"
    /** The guest's /private/var/oneios as Android sees it while iOS is off (checked on an S22 Ultra, 2026-12-26). */
    const val GUEST_ONEIOS = "$STAGE/ikernel-root/private/var/oneios"
    /** Where the iOS-side `oneios-ipa watch --inbox` looks (inside the guest). */
    const val GUEST_IPA_INBOX = "/private/var/oneios/ipa-inbox"
}

/** A shell script the app runs through `su` (script text on stdin of `su -c sh`). Built only from fixed pieces and checked values. */
data class RootScript(val text: String)

object Shell {
    /** POSIX single-quote a word. Used for every value that did not come from a fixed constant. */
    fun quote(s: String): String = "'" + s.replace("'", "'\\''") + "'"

    private val HEREDOC_TAG = "ONEIOS_EOF"

    /** Wrap `body` lines as a quoted here-document for `command` (no expansion inside). Refuses text that holds the tag, NUL or CR. */
    fun heredoc(command: String, body: List<String>): String {
        require(body.none { it == HEREDOC_TAG || it.contains('\u0000') || it.contains('\r') || it.contains('\n') }) {
            "unsafe text for a here-document"
        }
        return buildString {
            append(command).append(" <<'").append(HEREDOC_TAG).append("'\n")
            body.forEach { append(it).append('\n') }
            append(HEREDOC_TAG).append('\n')
        }
    }
}

/** Lines the root script prints: `@@RESULT name value...`, `@@REFUSED reason`, and plain progress text. */
data class RootOutput(val results: Map<String, String>, val refused: String?, val lines: List<String>) {
    val ok: Boolean get() = refused == null
    companion object {
        fun parse(text: String): RootOutput {
            val lines = text.lines().filter { it.isNotEmpty() }
            val results = LinkedHashMap<String, String>()
            var refused: String? = null
            for (l in lines) {
                when {
                    l.startsWith("@@RESULT ") -> {
                        val rest = l.removePrefix("@@RESULT ")
                        val i = rest.indexOf(' ')
                        if (i < 0) results[rest] = "" else results[rest.substring(0, i)] = rest.substring(i + 1)
                    }
                    l.startsWith("@@REFUSED") -> refused = l.removePrefix("@@REFUSED").trim().ifEmpty { "refused" }
                }
            }
            return RootOutput(results, refused, lines)
        }
    }
}
