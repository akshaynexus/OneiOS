package org.oneios.companion.core

enum class StageState { PENDING, RUNNING, DONE, FAILED, SKIPPED }

data class Stage(val id: String, val title: String, val state: StageState = StageState.PENDING, val detail: String = "")

/** The Switch screen's stage list (like OneOS's SetupTimeline): each stage has a state, a detail line and may be retried. */
object Stages {
    const val ROOT = "root"; const val STAGE = "stage"; const val QUEUE = "queue"; const val WARM = "warm"; const val FLAGS = "flags"; const val SWITCH = "switch"

    fun plan(warm: Boolean, hasQueuedIpas: Boolean): List<Stage> = buildList {
        add(Stage(ROOT, "Check root"))
        add(Stage(STAGE, "Check the OneiOS stage"))
        add(Stage(FLAGS, "Check flags"))
        add(if (hasQueuedIpas) Stage(QUEUE, "Hand IPAs to the guest inbox") else Stage(QUEUE, "Hand IPAs to the guest inbox", StageState.SKIPPED, "nothing queued"))
        add(if (warm) Stage(WARM, "Check shader caches") else Stage(WARM, "Check shader caches", StageState.SKIPPED, "off"))
        add(Stage(SWITCH, "Switch to iOS"))
    }

    fun update(list: List<Stage>, id: String, state: StageState, detail: String = ""): List<Stage> =
        list.map { if (it.id == id) it.copy(state = state, detail = detail) else it }

    /** The next stage to run, or null when all are done/skipped; a failed stage stops the run. */
    fun next(list: List<Stage>): Stage? {
        if (list.any { it.state == StageState.FAILED }) return null
        return list.firstOrNull { it.state == StageState.PENDING || it.state == StageState.RUNNING }
    }
}
