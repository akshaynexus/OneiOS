package org.oneios.companion.core

/** The boot page's steps, read from what the switch really logged (switch.log's `[n/5]` stages). No time estimate, no percentage. */
object BootSteps {
    enum class Step(val title: String) {
        CHECK("Check this phone"), PREPARE("Prepare iOS"), WAY_BACK("Set up the way back"), CLOSE_ONE_UI("Close One UI"), START_IOS("Start iOS")
    }
    enum class Mark { DONE, RUNNING, WAITING, FAILED }

    /** What this attempt has logged so far. [matched]: its own header was seen; the log also holds every earlier switch. */
    data class Log(val matched: Boolean = false, val stage: Int = 0, val line: String = "", val failure: String? = null, val launched: Boolean = false)

    private val STAGE = Regex("""=== \[([1-5])/5] \d\d:\d\d:\d\d (.+) ===""")

    fun accept(log: Log, attempt: String, raw: String): Log {
        val line = raw.trim()
        if (!log.matched) return if (line == "=== OneOS switch attempt $attempt ===") log.copy(matched = true) else log
        if (log.failure != null || log.launched) return log
        STAGE.matchEntire(line)?.let { return log.copy(stage = it.groupValues[1].toInt(), line = it.groupValues[2]) }
        return when {
            line == "=== ONEIOS SESSION LAUNCHED ===" -> log.copy(launched = true)
            line.startsWith("PREFLIGHT REFUSED:") -> log.copy(failure = line.substringAfter(':').trim().ifEmpty { "The checks refused the switch" })
            line.startsWith("!!! ") -> log.copy(failure = line.removePrefix("!!! "))
            line.startsWith("nsenter:") || line.startsWith("setsid:") -> log.copy(failure = line)
            line.startsWith("CHECKING: ") -> log.copy(line = line.removePrefix("CHECKING: "))
            line.startsWith("iKernel: ") -> log.copy(line = line.removePrefix("iKernel: "))
            else -> log
        }
    }

    /** [started]: root accepted the switch. [failed]: a check before that stopped it. */
    fun marks(started: Boolean, log: Log, failed: Boolean = false): Map<Step, Mark> {
        val now = when {
            !started -> Step.CHECK
            log.launched || log.stage >= 4 -> Step.START_IOS
            log.stage == 3 -> Step.CLOSE_ONE_UI
            log.stage >= 1 -> Step.WAY_BACK
            else -> Step.PREPARE
        }
        val stopped = failed || log.failure != null
        return Step.entries.associateWith {
            when {
                it < now -> Mark.DONE
                it > now -> Mark.WAITING
                stopped -> Mark.FAILED
                else -> Mark.RUNNING
            }
        }
    }

    /** Follows switch.log from [offset] bytes on. It ends by itself after ten minutes; One UI is long gone by then. */
    fun follow(offset: Long): RootScript {
        require(offset >= 0) { "bad offset" }
        return RootScript("# FOLLOW_SWITCH_LOG\nexec timeout 590 tail -c +${offset + 1} -f ${Shell.quote("${Paths.STAGE}/${Paths.SWITCH_LOG}")}\n")
    }

    private val ATTEMPT = Regex("([0-9]{1,18}\\.[0-9]{1,10}) ([0-9]{1,18})")

    /** `@@RESULT switch-attempt <id> <log offset>` from the root script's answer. */
    fun attempt(r: ExecResult): Pair<String, Long>? =
        r.results["switch-attempt"]?.let { ATTEMPT.matchEntire(it.trim()) }?.let { it.groupValues[1] to it.groupValues[2].toLong() }
}
