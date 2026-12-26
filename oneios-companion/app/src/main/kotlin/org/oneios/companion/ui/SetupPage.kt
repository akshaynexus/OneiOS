package org.oneios.companion.ui

import android.Manifest
import android.app.Activity
import android.graphics.Typeface
import android.net.ConnectivityManager
import android.os.Build
import android.os.StatFs
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.widget.SeslProgressBar
import org.oneios.companion.R
import org.oneios.companion.SetupJob
import org.oneios.companion.core.IosChoice
import org.oneios.companion.core.SetupProgress
import org.oneios.companion.core.SetupStep
import org.oneios.companion.core.ToolEvents

/** Installs iOS on this phone, start to end, with no PC. The work itself runs in [SetupJob]. */
internal class SetupPage(private val a: Activity) : Page {
    override val title = "Set up iOS"
    override val view = a.column()
    private val status = a.layoutInflater.inflate(R.layout.setup_status, view, false)
    private val line = status.findViewById<TextView>(R.id.setup_line)
    private val bar = status.findViewById<SeslProgressBar>(R.id.setup_bar)
    private val button = status.findViewById<Button>(R.id.setup_button)
    private val rows = a.column()
    private var ios = IosChoice.entries.first()
    /** What [rows] shows now, so a progress line doesn't rebuild the page under a finger. */
    private var shown: Any? = null

    init { view.addView(rows); view.addView(status) }

    override fun onShow() {
        SetupJob.watcher = ::render
        shown = null
        render(SetupJob.state)
    }

    override fun onHide() { SetupJob.watcher = null }

    private fun render(s: SetupJob.State) {
        val running = s as? SetupJob.State.Running
        val p = running?.progress
        val key: Any = if (running != null) p?.step ?: SetupStep.CHECK else s to ios
        if (key != shown) { shown = key; rows.removeAllViews(); if (running != null) steps(p?.step ?: SetupStep.CHECK) else if (s != SetupJob.State.Done) choices(s) }

        bar.visibility = if (running != null) View.VISIBLE else View.GONE
        bar.isIndeterminate = p?.fraction == null
        p?.fraction?.let { bar.progress = (it * 1000).toInt() }
        line.text = when (s) {
            is SetupJob.State.Running -> if (s.stopping) "Stopping\u2026" else p?.let(::words) ?: "Starting\u2026"
            is SetupJob.State.Failed -> s.why
            SetupJob.State.Stopped -> "Stopped. What was already downloaded is kept."
            SetupJob.State.Done -> "iOS is installed. The first start takes a few minutes longer than usual."
            SetupJob.State.Idle -> "One UI and your files stay as they are. You can use the phone while this runs."
        }
        button.isEnabled = running?.stopping != true && IosChoice.supported(Build.MODEL)
        button.text = when (s) {
            is SetupJob.State.Running -> "Stop"
            SetupJob.State.Done -> "Done"
            SetupJob.State.Idle -> "Install"
            else -> "Continue"
        }
        button.setOnClickListener {
            when (SetupJob.state) {
                is SetupJob.State.Running -> a.confirm("Stop setup?", "What was already downloaded is kept, so you can continue later.", "Stop") { SetupJob.stop() }
                SetupJob.State.Done -> a.finish()
                else -> ask()
            }
        }
    }

    private fun words(p: SetupProgress): String = buildString {
        append(p.line)
        p.fraction?.let { append(" \u00B7 ${(it * 100).toInt()}%") }
        p.secondsLeft?.takeIf { it >= 60 }?.let { append(if (it < 3600) " \u00B7 ${it / 60} min left" else " \u00B7 ${it / 3600} h ${it % 3600 / 60} min left") }
    }

    private fun choices(s: SetupJob.State) {
        rows.section(null).apply {
            if (!IosChoice.supported(Build.MODEL)) { row("Not available on this phone yet", "${Build.MODEL} needs a different iOS version, which this app can't install."); return }
            row("iOS version", "iOS ${ios.version}", chevron = true) {
                val all = IosChoice.entries
                a.choose("iOS version", all.map { "iOS ${it.version}" + if (it == all.first()) " (recommended)" else "" }, all.indexOf(ios)) { ios = all[it]; render(SetupJob.state) }
            }
        }
        rows.section("Before you start").apply {
            val free = free()
            val short = free < ios.roomBytes && s !is SetupJob.State.Stopped
            row("Free space", "About ${ToolEvents.gb(ios.roomBytes)} while installing. This phone has ${ToolEvents.gb(free)} free." + if (short) " Make room first." else "")
            row("Download", "${ToolEvents.gb(ios.downloadBytes)} from Apple. Wi-Fi is best.")
            row("Power", "Keep the phone charging. It pauses by itself if the phone gets hot.")
        }
    }

    private fun steps(now: SetupStep) {
        val card = rows.section("Installing")
        for (step in SetupStep.entries) card.row(step.title).apply {
            val word = if (step < now) "Done" else if (step == now) "Now" else ""
            addView(a.text(word, 14f, secondary = step != now).apply { if (step == now) setTypeface(typeface, Typeface.BOLD) }, LinearLayout.LayoutParams(-2, -2))
            alpha = if (step > now) 0.5f else 1f
        }
    }

    private fun free() = StatFs("/data").availableBytes

    /** A setup that goes on needs less room than a new one, so this only warns; the tool measures and has the last word. */
    private fun ask() {
        val free = free()
        if (free < ios.roomBytes) a.confirm("Not enough free space", "Installing needs about ${ToolEvents.gb(ios.roomBytes)}, and this phone has ${ToolEvents.gb(free)} free. Continuing only works if most of iOS is already downloaded.", "Continue anyway") { network() }
        else network()
    }

    private fun network() {
        val metered = a.getSystemService(ConnectivityManager::class.java).isActiveNetworkMetered
        val go = {
            if (Build.VERSION.SDK_INT >= 33) a.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 0)
            SetupJob.start(a, ios)
        }
        if (metered) a.confirm("Use mobile data?", "This phone isn't on unlimited Wi-Fi. Setup downloads up to ${ToolEvents.gb(ios.downloadBytes)}.", "Download anyway", go) else go()
    }
}
