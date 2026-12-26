package org.oneios.companion.core

data class SwitchOptions(
    val engine: Engine = Engine.IKERNEL,
    val mode: SessionMode = SessionMode.TAKEOVER,
    val checkCaches: Boolean = true,
    /** The guest's `oneios` directory; null = look for it (without one, queued IPAs stay queued and the switch still runs). */
    val guestOneiosDir: String? = null,
    /** This app's own versionCode: the last-resort number given to the root script's switch (it only logs it). */
    val ownVersionCode: Long = 1,
    /** A copy of the fork's root script the app carries: installed into the stage only when the stage has none. */
    val bundledRootScript: BundledScript? = null,
    /** Told once root accepted the switch: the attempt's id and where its part of switch.log starts. */
    val onAttempt: (String, Long) -> Unit = { _, _ -> },
)

/**
 * The Switch screen's run: Check root -> Check stage -> Check flags -> hand IPAs over -> Check caches -> Switch.
 * A failed stage stops the run and nothing after it executes. Only the last stage changes the session; the earlier ones read,
 * except the IPA hand-over, which moves files out of the Android-side staging dir.
 */
class SwitchFlow(private val exec: RootExec) {
    fun run(o: SwitchOptions, onUpdate: (List<Stage>) -> Unit, onLine: (String) -> Unit = {}): List<Stage> {
        val queued = IpaListing.parse(exec.run(IpaQueue.listScript(), onLine).output).isNotEmpty()
        var list = Stages.plan(warm = o.checkCaches, hasQueuedIpas = queued)
        onUpdate(list)
        while (true) {
            val stage = Stages.next(list) ?: break
            list = Stages.update(list, stage.id, StageState.RUNNING); onUpdate(list)
            val (state, detail) = runStage(stage.id, o, onLine)
            list = Stages.update(list, stage.id, state, detail); onUpdate(list)
        }
        return list
    }

    private fun runStage(id: String, o: SwitchOptions, onLine: (String) -> Unit): Pair<StageState, String> = when (id) {
        Stages.ROOT -> {
            val r = exec.run(Preflight.root(), onLine)
            val uid = r.results["uid"]
            when {
                r.error != null -> StageState.FAILED to r.error
                uid == "0" -> StageState.DONE to "uid 0"
                else -> StageState.FAILED to "su did not give root (uid ${uid ?: "unknown"}): allow this app in the root manager"
            }
        }
        Stages.STAGE -> stage(o, onLine)
        Stages.FLAGS -> flags(o, onLine)
        Stages.QUEUE -> queue(o, onLine)
        Stages.WARM -> {
            val r = exec.run(CacheWarm.status(), onLine)
            val caches = r.output.lines().filter { it.startsWith("@@CACHE ") }
            // Informational only: a cold cache is slow once, not wrong.
            when {
                r.error != null -> StageState.SKIPPED to "could not read caches: ${r.error}"
                caches.isEmpty() -> StageState.DONE to "no shader caches yet: the first boot compiles them (slow once)"
                else -> StageState.DONE to caches.joinToString("; ") { it.removePrefix("@@CACHE ").substringAfterLast('/') }
            }
        }
        Stages.SWITCH -> {
            val r = exec.run(SwitchCommand.toIos(o.engine, o.mode, o.ownVersionCode), onLine)
            if (SwitchCommand.switchStarted(r)) BootSteps.attempt(r)?.let { o.onAttempt(it.first, it.second) }
            if (SwitchCommand.switchStarted(r)) StageState.DONE to "${o.engine.word}, ${if (o.engine == Engine.IKERNEL) "takeover" else o.mode.word}" else StageState.FAILED to SwitchCommand.switchProblem(r)
        }
        else -> StageState.FAILED to "unknown stage $id"
    }

    private fun stage(o: SwitchOptions, onLine: (String) -> Unit): Pair<StageState, String> {
        val b = o.bundledRootScript
        val have = exec.run(StageScripts.check(), onLine)
        // Only a MISSING root script is installed; a different one is left alone (it may be the one the runtime was staged with).
        if (b != null && have.results["rootscript"]?.startsWith("missing") == true) {
            val i = exec.run(StageScripts.install(b.path, b.sha256), onLine)
            if (!i.ok) return StageState.FAILED to "could not install the root script: ${i.problem()}"
        }
        val r = exec.run(Preflight.stage(), onLine)
        return if (r.ok) StageState.DONE to Paths.STAGE else StageState.FAILED to r.problem()
    }

    private fun flags(o: SwitchOptions, onLine: (String) -> Unit): Pair<StageState, String> {
        val r = exec.run(ConfCommands.readFile(), onLine)
        if (r.error != null) return StageState.FAILED to r.error
        val f = FlagSet.parse(r.output)
        if (!r.ok) return StageState.FAILED to r.problem()
        if (f.entries.isEmpty()) return StageState.DONE to "no changed settings: the runtime's defaults apply"
        val display = f["display"]
        return when {
            o.engine == Engine.IKERNEL && display != null && display != "drm" ->
                StageState.FAILED to "iKernel needs display=drm, the config says display=$display (Flags screen)"
            display == null -> StageState.DONE to "${f.entries.size} flags; display not set, the runtime default applies"
            else -> StageState.DONE to "${f.entries.size} flags, display=$display"
        }
    }

    private fun queue(o: SwitchOptions, onLine: (String) -> Unit): Pair<StageState, String> {
        val dir = o.guestOneiosDir ?: exec.run(IpaQueue.guestDirScript(), onLine).results["guest"]
            ?: return StageState.SKIPPED to "apps stay queued: iOS's data was not found on this phone"
        val r = exec.run(IpaQueue.deliverScript(dir), onLine)
        return if (r.ok) StageState.DONE to "moved into $dir/ipa-inbox" else StageState.FAILED to r.problem()
    }
}
