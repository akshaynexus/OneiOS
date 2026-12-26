package org.oneios.companion.ui

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.view.WindowInsets
import android.widget.FrameLayout
import androidx.appcompat.app.AppCompatActivity
import dev.oneuiproject.oneui.layout.ToolbarLayout
import org.oneios.companion.R

/** One page opened from a tab: setup, the runtime settings, the shader caches or the logs. */
class PageActivity : AppCompatActivity() {
    private var page: Page? = null

    internal enum class Which(val make: (Activity) -> Page) {
        SETUP({ SetupPage(it) }), SETTINGS({ FlagsPage(it) }), CACHES({ CachesPage(it) }), LOGS({ LogsPage(it) })
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val which = Which.entries.firstOrNull { it.name == intent.getStringExtra(WHICH) }
        if (which == null) { finish(); return }
        setContentView(R.layout.activity_page)
        val page = which.make(this).also { this.page = it }
        findViewById<ToolbarLayout>(R.id.toolbar).apply {
            setTitle(page.title)
            setNavigationButtonOnClickListener { onBackPressedDispatcher.onBackPressed() }
            setOnApplyWindowInsetsListener { v, insets ->
                val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
                v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
                insets
            }
        }
        findViewById<FrameLayout>(R.id.content).addView(page.view)
    }

    override fun onStart() { super.onStart(); page?.onShow() }

    override fun onStop() { page?.onHide(); super.onStop() }

    internal companion object {
        private const val WHICH = "which"
        fun intent(c: Context, which: Which): Intent = Intent(c, PageActivity::class.java).putExtra(WHICH, which.name)
    }
}
