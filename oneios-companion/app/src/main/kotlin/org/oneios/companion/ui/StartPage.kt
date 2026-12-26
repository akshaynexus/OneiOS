package org.oneios.companion.ui

import android.app.Activity
import android.content.Context
import android.os.Build
import android.widget.Button
import org.oneios.companion.Root
import org.oneios.companion.core.DeviceProfiles
import org.oneios.companion.core.Engine
import org.oneios.companion.core.IpaListing
import org.oneios.companion.core.IpaQueue
import org.oneios.companion.core.RootStatus
import org.oneios.companion.core.SwitchCommand

private fun Context.prefs() = getSharedPreferences("companion", Context.MODE_PRIVATE)

/** Which engine Switch to iOS starts; Options changes it. */
internal fun Context.chosenEngine(): Engine = Engine.parse(prefs().getString("engine", null)) ?: Engine.IKERNEL
internal fun Context.chooseEngine(e: Engine) = prefs().edit().putString("engine", e.word).apply()

/** Whether iOS can start now, and the button that starts it. */
internal class StartPage(private val a: Activity, private val go: Button, private val subtitle: (String?) -> Unit) : Page {
    override val title = "OneiOS"
    override val view = a.column()
    private val work = Work(a)
    /** The last good answer, shown at once: the check takes about 10 s, and the switch runs its own before it closes One UI. */
    private var shown: RootStatus? = a.prefs().getString(LAST_READY, null)?.let(RootStatus::parse)
    private var waiting = 0

    private var setUp = false

    init { go.setOnClickListener { if (setUp) a.startActivity(PageActivity.intent(a, PageActivity.Which.SETUP)) else ask() } }

    override fun onShow() {
        render(shown, null)
        work.io({
            val queued = IpaListing.parse(Root.exec.run(IpaQueue.listScript()) {}.output).size
            queued to Root.exec.run(SwitchCommand.status()) {}
        }) { r ->
            val res = r.getOrNull()?.second
            waiting = r.getOrNull()?.first ?: 0
            val ok = res != null && res.output.lines().any { it.trim() == "@@OK status" }
            shown = if (ok) RootStatus.parse(res.output) else null
            a.prefs().edit().putString(LAST_READY, res?.output.takeIf { isReady(shown) }).apply()
            render(shown, if (ok) null else res?.problem() ?: r.exceptionOrNull()?.message ?: "Root did not answer.")
        }
    }

    private fun render(s: RootStatus?, problem: String?) {
        view.removeAllViews()
        val ready = isReady(s)
        subtitle(if (ready) "Ready to switch" else null)
        val missing = problem != null && ("exit 127" in problem || "No such file" in problem)
        // No OneiOS, no runtime or no image: this app installs them itself.
        setUp = missing || (s != null && !s.sessionOpen && (!s.stage || s.image == null || s.runtime == null))
        go.isEnabled = ready || setUp
        go.text = if (setUp) "Set up iOS" else "Switch to iOS"
        val state = view.section("Status")
        when {
            setUp -> state.row("iOS isn't installed yet", "This app downloads and installs it. No PC needed.")
            s == null && problem == null -> state.row("Checking this phone\u2026")
            s == null -> state.row("Can't reach OneiOS", "$problem\nAllow this app in your root manager, then tap to try again.") { onShow() }
            s.sessionOpen -> state.row("iOS is running", "Go back to One UI before switching again.")
            s.ready == false -> state.row("Can't switch yet", (s.readyWhy ?: "The phone is not ready.") + "\nTap to check again.") { onShow() }
            else -> state.row("Ready to switch", "One UI closes while iOS runs, and comes back when you leave iOS.")
        }
        if (waiting > 0) state.row(if (waiting == 1) "1 app waiting" else "$waiting apps waiting", if (waiting == 1) "iOS gets it with the next switch." else "iOS gets them with the next switch.")
        val phone = DeviceProfiles.forModel(Build.MODEL)
        view.section("About").apply {
            row(if (phone == DeviceProfiles.generic) Build.MODEL else phone.title, if (phone == DeviceProfiles.generic) null else Build.MODEL)
            if (s != null && s.stage) row(s.image?.let { "iOS $it" } ?: "No iOS image", "Runtime ${s.runtime ?: "not installed"} \u00B7 ${a.chosenEngine().title}")
        }
        view.section("Coming back to One UI").row("Hold Volume Up + Volume Down", "For 3 seconds. Still stuck? Hold Power + Volume Down.")
    }

    private fun isReady(s: RootStatus?) = s != null && s.stage && !s.sessionOpen && s.ready != false && s.image != null && s.runtime != null

    private fun ask() {
        val e = a.chosenEngine()
        a.confirm("Switch to iOS?", "One UI closes and iOS takes over the screen.\n\n$BACK", "Switch") { a.startActivity(BootActivity.intent(a, e)) }
    }

    companion object {
        private const val LAST_READY = "last_ready"
        const val BACK = "To come back, hold Volume Up + Volume Down for 3 seconds. Still stuck? Hold Power + Volume Down."
    }
}
