package org.oneios.companion.ui

import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.graphics.Typeface
import android.os.Bundle
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import java.io.File
import java.security.MessageDigest
import org.oneios.companion.R
import org.oneios.companion.Root
import org.oneios.companion.core.BootSteps
import org.oneios.companion.core.BundledScript
import org.oneios.companion.core.Engine
import org.oneios.companion.core.Paths
import org.oneios.companion.core.StageState
import org.oneios.companion.core.SwitchFlow
import org.oneios.companion.core.SwitchOptions

/**
 * Runs the switch and shows its real steps. The page holds the phone meanwhile: no Back, no system bars, no rotation, the screen
 * stays on. The volume keys, the way back, are left alone. Once One UI stops, this app stops with it; a refusal unlocks the page.
 */
class BootActivity : AppCompatActivity() {
    private val work = Work(this)
    private lateinit var steps: LinearLayout
    private var started = false
    private var failed = false
    private var log = BootSteps.Log()
    private var locked = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_boot)
        findViewById<View>(R.id.boot_window).setOnApplyWindowInsetsListener { v, insets ->
            val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }
        val column = findViewById<LinearLayout>(R.id.boot_column)
        steps = column.section(null)
        column.section("Coming back to One UI").row("Hold Volume Up + Volume Down", "For 3 seconds. Still stuck? Hold Power + Volume Down.")
        findViewById<View>(R.id.boot_close).setOnClickListener { finish() }
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (locked) Toast.makeText(this@BootActivity, "iOS is starting. This finishes in a moment.", Toast.LENGTH_LONG).show() else finish()
            }
        })
        val engine = Engine.parse(intent.getStringExtra(ENGINE))
        // Rebuilt after the app was stopped: the switch belongs to root by then. Never start a second one.
        if (savedInstanceState != null || engine == null) { finish(); return }
        lock(true)
        if (intent.getBooleanExtra(PREVIEW, false)) {
            started = true
            log = BootSteps.Log(matched = true, stage = 3)
            render("Stopping the One UI framework")
        } else {
            render("Checking this phone\u2026")
            begin(engine)
        }
    }

    private fun begin(engine: Engine) {
        val version = runCatching { packageManager.getPackageInfo(packageName, 0).longVersionCode }.getOrDefault(1L).coerceAtLeast(1L)
        work.io({
            val bundled = bundledRootScript()
            try {
                SwitchFlow(Root.exec).run(
                    SwitchOptions(engine = engine, ownVersionCode = version, bundledRootScript = bundled, onAttempt = { id, offset -> follow(id, offset) }),
                    { list ->
                        val now = list.firstOrNull { it.state == StageState.RUNNING }
                        if (now != null) runOnUiThread { if (!isDestroyed && !started) render(now.title) }
                    },
                )
            } finally { bundled?.let { File(it.path).delete() } }
        }) { r ->
            val bad = r.getOrNull()?.firstOrNull { it.state == StageState.FAILED }
            when {
                r.isFailure -> refused(r.exceptionOrNull()?.message ?: "The switch could not start.")
                bad != null -> refused("${bad.title}: ${bad.detail}")
                // An older root script names no attempt: the page can't follow its log, but the switch runs.
                !started -> { started = true; render("Preparing iOS\u2026") }
            }
        }
    }

    /** Reads this attempt's part of the log until One UI stops, or until it says why it did not. */
    private fun follow(id: String, offset: Long) {
        runOnUiThread { started = true; render("Preparing iOS\u2026") }
        Thread {
            Root.exec.run(BootSteps.follow(offset)) { raw ->
                runOnUiThread {
                    val next = BootSteps.accept(log, id, raw)
                    if (isDestroyed || failed || next == log) return@runOnUiThread
                    log = next
                    val why = next.failure
                    if (why != null) refused(why) else render(if (next.launched) "Starting iOS\u2026" else next.line.ifEmpty { "Preparing iOS\u2026" })
                }
            }
        }.apply { isDaemon = true }.start()
    }

    private fun refused(why: String) {
        failed = true
        lock(false)
        findViewById<TextView>(R.id.boot_title).text = "iOS didn't start"
        findViewById<View>(R.id.boot_spinner).visibility = View.GONE
        findViewById<View>(R.id.boot_close).visibility = View.VISIBLE
        render("$why\nYou're still in One UI.")
    }

    private fun render(status: String) {
        findViewById<TextView>(R.id.boot_status).text = status
        steps.removeAllViews()
        for ((step, mark) in BootSteps.marks(started, log, failed)) {
            val word = when (mark) {
                BootSteps.Mark.DONE -> "Done"
                BootSteps.Mark.RUNNING -> "Now"
                BootSteps.Mark.WAITING -> ""
                BootSteps.Mark.FAILED -> "Stopped"
            }
            steps.row(step.title).apply {
                addView(text(word, 14f, secondary = mark != BootSteps.Mark.RUNNING).apply { if (mark == BootSteps.Mark.RUNNING) setTypeface(typeface, Typeface.BOLD) })
                alpha = if (mark == BootSteps.Mark.WAITING) 0.5f else 1f
            }
        }
    }

    private fun lock(on: Boolean) {
        locked = on
        window.insetsController?.apply {
            systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (on) hide(WindowInsets.Type.systemBars()) else show(WindowInsets.Type.systemBars())
        }
        requestedOrientation = if (on) ActivityInfo.SCREEN_ORIENTATION_LOCKED else ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        if (on) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
    }

    internal companion object {
        private const val ENGINE = "engine"
        private const val PREVIEW = "preview"
        fun intent(c: Context, engine: Engine, preview: Boolean = false): Intent =
            Intent(c, BootActivity::class.java).putExtra(ENGINE, engine.word).putExtra(PREVIEW, preview)
    }
}

/** True when the build put a copy of oneios_root.sh into this APK. */
internal fun Context.hasBundledRootScript(): Boolean = runCatching { assets.list("root")?.contains("oneios_root.sh") == true }.getOrDefault(false)

/** Copies the bundled root script to a file root can read, with its checksum; null when the APK has none. Off the main thread; delete the file afterwards. */
internal fun Context.bundledRootScript(): BundledScript? {
    if (!hasBundledRootScript()) return null
    val f = File(cacheDir, "oneios_root.sh")
    assets.open(Paths.ROOT_SCRIPT_ASSET).use { i -> f.outputStream().use { o -> i.copyTo(o) } }
    return BundledScript(f.absolutePath, MessageDigest.getInstance("SHA-256").digest(f.readBytes()).joinToString("") { "%02x".format(it) })
}
