package org.oneios.companion.core

enum class Engine(val word: String, val title: String) {
    IKERNEL("ikernel", "iKernel (alpha, faster)"),
    XNU("xnu", "XNU (real Apple kernel, stable)");
    companion object { fun parse(w: String?): Engine? = values().firstOrNull { it.word == w } }
}

enum class SessionMode(val word: String) { TAKEOVER("takeover"), HOSTED("hosted") }

/** What `oneios_root.sh return` answered. */
enum class ReturnOutcome { NO_SESSION, STARTED, REFUSED, UNKNOWN }

object SwitchCommand {
    /**
     * `oneios_root.sh switch <V> 1 <mode> <engine>`. The root script only wants a decimal versionCode (it logs it as the
     * app's version in xnuhost's versions line), so the OneOS app is not needed: V is the installed OneOS app's versionCode
     * when there is one (what `oneios-tool phone switch` passes), else the last one in switch.log, else [ownVersionCode]
     * (this app's own). The script never refuses for a missing number. It prints `@@RESULT versionCode <V> <source>`.
     * iKernel forces takeover in the root script.
     */
    fun toIos(engine: Engine = Engine.IKERNEL, mode: SessionMode = SessionMode.TAKEOVER, ownVersionCode: Long = 1): RootScript {
        require(ownVersionCode in 1..2_000_000_000L) { "bad versionCode $ownVersionCode" }
        val effectiveMode = if (engine == Engine.IKERNEL) SessionMode.TAKEOVER else mode
        val text = """
            cd ${Paths.STAGE} || exit 2
            V=${'$'}(dumpsys package ${Paths.ONEOS_APP_ID} 2>/dev/null | grep -m 1 -o 'versionCode=[0-9]*' | tr -dc '0-9')
            SRC=oneos-app
            case "${'$'}V" in ''|*[!0-9]*) V=${'$'}(grep -o '=== OneOS app switch .* versionCode [0-9]*' ${Paths.SWITCH_LOG} 2>/dev/null | tail -n 1 | grep -o '[0-9]*${'$'}'); SRC=switch.log ;; esac
            case "${'$'}V" in ''|*[!0-9]*) V=$ownVersionCode; SRC=companion ;; esac
            echo "@@RESULT versionCode ${'$'}V ${'$'}SRC"
            sh ${Paths.ROOT_SCRIPT} switch "${'$'}V" 1 ${effectiveMode.word} ${engine.word}
        """.trimIndent() + "\n"
        return RootScript(text)
    }

    /** The root script prints `@@OK switch` once the detached switch has been launched; exit 0 alone is not enough. */
    fun switchStarted(r: ExecResult): Boolean = r.ok && r.output.lines().any { it.trim() == "@@OK switch" }

    fun switchProblem(r: ExecResult): String =
        if (r.ok) "the root script did not confirm the switch: " + r.output.lines().lastOrNull { it.isNotBlank() }.orEmpty().take(160) else r.problem()

    /** Back to One UI (the root script's `return` verb). Answers `@@OK return nothing` when no session is open. */
    fun backToOneUi(): RootScript =
        RootScript("cd ${Paths.STAGE} || exit 2\nsh ${Paths.ROOT_SCRIPT} return\n")

    fun parseReturn(r: ExecResult): Pair<ReturnOutcome, String> {
        val lines = r.output.lines().map { it.trim() }
        return when {
            r.error != null -> ReturnOutcome.UNKNOWN to r.error
            r.refused != null -> ReturnOutcome.REFUSED to r.refused!!
            "@@OK return nothing" in lines -> ReturnOutcome.NO_SESSION to "No iOS session is open: nothing to return from."
            "@@OK return started" in lines -> ReturnOutcome.STARTED to "Returning to One UI. The screen switches back in a few seconds."
            else -> ReturnOutcome.UNKNOWN to r.problem()
        }
    }

    /** Read-only: what is staged, whether a session is open, whether a switch would start (`status` starts nothing). */
    fun status(): RootScript = RootScript("cd ${Paths.STAGE} 2>/dev/null; sh ${Paths.STAGE}/${Paths.ROOT_SCRIPT} status\n")
}

/** `oneios_root.sh status`, read into plain facts for the Start tab. */
data class RootStatus(
    val stage: Boolean, val runtime: String?, val image: String?,
    val sessionOpen: Boolean, val sessionState: String?, val ready: Boolean?, val readyWhy: String?,
) {
    /** Plain-wording lines for the screen. */
    fun summary(): List<String> = buildList {
        add(if (!stage) "Set up: no. OneiOS is not on this phone yet." else "Set up: yes")
        if (stage) {
            add("Runtime: ${runtime ?: "not installed"}")
            add("iOS image: ${image ?: "not installed"}")
        }
        add(if (sessionOpen) "iOS is running (${sessionState ?: "open"})" else "iOS is not running")
        when (ready) {
            true -> add("Ready to switch: yes")
            false -> add("Ready to switch: no${readyWhy?.let { " - $it" } ?: ""}")
            null -> {}
        }
    }

    companion object {
        fun parse(output: String): RootStatus {
            val r = RootOutput.parse(output).results
            fun words(k: String) = r[k]?.split(' ').orEmpty()
            val rt = words("runtime"); val im = words("image"); val se = words("session"); val rd = r["ready"]
            return RootStatus(
                stage = r["stage"]?.startsWith("present") == true,
                runtime = rt.firstOrNull()?.takeIf { it != "none" },
                image = if (im.firstOrNull() == "none" || im.size < 3) null else "${im[1]} (${im[2]})",
                sessionOpen = se.firstOrNull() == "open",
                sessionState = se.getOrNull(1),
                ready = rd?.let { it.startsWith("1") },
                readyWhy = rd?.takeIf { !it.startsWith("1") }?.substringAfter(' ', "")?.ifBlank { null },
            )
        }
    }
}

/** A copy of the fork's `oneios_root.sh` the build put in the APK, copied out to a file root can read, with its checksum. */
data class BundledScript(val path: String, val sha256: String)

/**
 * Putting `bin/oneios_root.sh` into the stage, the way `oneios-tool app stage-scripts` does (copy to .part, root:root, 0700,
 * rename), so the app does not need the OneOS app for it. The script's own header says the stage copy is root's and writable by
 * root only; the checksum of the copy is compared before and after. Never replaces a running session's files.
 */
object StageScripts {
    /** Refuses while a session of this boot has not returned (the root script's own session_open test). */
    val NO_SESSION: String =
        "if [ \"\$(cat ${Shell.quote(Paths.STAGE + "/control/boot")} 2>/dev/null)\" = \"\$(cat /proc/sys/kernel/random/boot_id)\" ]; then\n" +
            "  case \"\$(cat ${Shell.quote(Paths.STAGE + "/control/state")} 2>/dev/null)\" in starting|running|returning) echo \"@@REFUSED an iOS session is open: return to One UI first\"; exit 3 ;; esac\n" +
            "fi\n"

    private val HEX64 = Regex("[0-9a-f]{64}")
    private val dst = "${Paths.STAGE}/${Paths.ROOT_SCRIPT}"

    /** The stage of a phone that has none yet: root's own folder. One that is there is only checked. */
    fun create(): RootScript {
        val st = Shell.quote(Paths.STAGE)
        return RootScript(
            "# STAGE_CREATE\numask 077\n" +
                "[ \"\$(id -u)\" = 0 ] || { echo \"@@REFUSED this app has no root access: allow it in your root manager\"; exit 3; }\n" +
                "[ ! -L $st ] || { echo \"@@REFUSED ${Paths.STAGE} is a link\"; exit 3; }\n" +
                "[ -d $st ] && exit 0\n" +
                "[ ! -e $st ] && mkdir $st && chown root:root $st && chmod 0700 $st || { echo \"@@FAILED could not make ${Paths.STAGE}\"; exit 2; }\n"
        )
    }

    fun check(): RootScript = RootScript(
        "# ROOTSCRIPT_CHECK\n" +
            "if [ -f ${Shell.quote(dst)} ]; then echo \"@@RESULT rootscript present \$(sha256sum ${Shell.quote(dst)} | cut -d' ' -f1)\"; else echo \"@@RESULT rootscript missing\"; fi\n"
    )

    fun install(source: String, sha256: String): RootScript {
        require(HEX64.matches(sha256)) { "bad checksum" }
        require(source.startsWith("/") && source.none { it == '\n' || it == '\'' || it == '\u0000' }) { "unsafe source path" }
        val src = Shell.quote(source); val d = Shell.quote(dst); val part = Shell.quote("$dst.part"); val st = Shell.quote(Paths.STAGE)
        return RootScript(
            "# ROOTSCRIPT_INSTALL\n" +
                "[ -d $st ] || { echo \"@@REFUSED OneiOS isn't set up on this phone yet\"; exit 3; }\n" +
                NO_SESSION +
                "[ \"\$(sha256sum $src | cut -d' ' -f1)\" = \"$sha256\" ] || { echo \"@@REFUSED the copy in the app does not match its checksum\"; exit 3; }\n" +
                "mkdir -p ${Shell.quote("${Paths.STAGE}/bin")} || exit 2\n" +
                "rm -f $part\n" +
                "cp $src $part && chown root:root $part && chmod 0700 $part && mv -f $part $d || { rm -f $part; echo \"@@FAILED could not install the root script\"; exit 2; }\n" +
                "sync\n" +
                "[ \"\$(sha256sum $d | cut -d' ' -f1)\" = \"$sha256\" ] || { echo \"@@FAILED the installed script does not match\"; exit 2; }\n" +
                "echo \"@@RESULT rootscript installed $sha256\"\n"
        )
    }
}
