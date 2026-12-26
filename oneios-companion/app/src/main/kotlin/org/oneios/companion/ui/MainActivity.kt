package org.oneios.companion.ui

import android.content.Intent
import android.os.Bundle
import android.view.View
import android.view.WindowInsets
import android.widget.Button
import android.widget.FrameLayout
import androidx.appcompat.app.AppCompatActivity
import androidx.core.widget.NestedScrollView
import com.google.android.material.bottomnavigation.BottomNavigationView
import dev.oneuiproject.oneui.layout.ToolbarLayout
import org.oneios.companion.R

/** Start, Apps, Options and Help under One UI's floating tab bar. All logic lives in :core; this only shows it. */
class MainActivity : AppCompatActivity() {
    private lateinit var apps: AppsPage
    private lateinit var pages: Map<Int, Page>
    private lateinit var toolbar: ToolbarLayout
    private var tab = R.id.tab_start

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)
        toolbar = findViewById(R.id.toolbar)
        apps = AppsPage(this)
        pages = mapOf(
            R.id.tab_start to StartPage(this, findViewById<Button>(R.id.primary)) { if (tab == R.id.tab_start) toolbar.expandedSubtitle = it },
            R.id.tab_apps to apps,
            R.id.tab_options to OptionsPage(this),
            R.id.tab_help to HelpPage(this),
        )

        val scroll = findViewById<NestedScrollView>(R.id.scroll)
        val footer = findViewById<View>(R.id.footer)
        val footerPadding = footer.paddingBottom
        // targetSdk 36 draws edge to edge: keep the page clear of the system bars.
        findViewById<View>(R.id.window).setOnApplyWindowInsetsListener { _, insets ->
            val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
            toolbar.setPadding(bars.left, bars.top, bars.right, 0)
            footer.setPadding(bars.left, 0, bars.right, footerPadding + bars.bottom)
            insets
        }
        // The button and the bar float over the cards (the footer's own background fades them out): the last row scrolls clear.
        footer.addOnLayoutChangeListener { _, _, _, _, _, _, _, _, _ ->
            if (scroll.paddingBottom != footer.height) scroll.post { scroll.setPadding(0, 0, 0, footer.height) }
        }
        tab = savedInstanceState?.getInt(TAB, tab)?.takeIf { it in pages } ?: tab
        findViewById<BottomNavigationView>(R.id.tabs).apply {
            selectedItemId = tab
            setOnItemSelectedListener { show(it.itemId); true }
        }
        show(tab)
    }

    private fun show(id: Int) {
        val page = pages.getValue(id)
        val content = findViewById<FrameLayout>(R.id.content)
        if (id != tab || content.childCount == 0) {
            content.removeAllViews()
            content.addView(page.view)
            findViewById<NestedScrollView>(R.id.scroll).scrollTo(0, 0)
        }
        tab = id
        findViewById<View>(R.id.primary).visibility = if (id == R.id.tab_start) View.VISIBLE else View.GONE
        toolbar.setTitle(page.title)
        toolbar.expandedSubtitle = null
        page.onShow()
    }

    override fun onRestart() {
        super.onRestart()
        pages.getValue(tab).onShow()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putInt(TAB, tab)
    }

    @Deprecated("the document picker result; startActivityForResult needs no extra library")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == REQ_PICK_IPA && resultCode == RESULT_OK) data?.data?.let { apps.picked(it) }
    }

    internal companion object {
        const val REQ_PICK_IPA = 41
        private const val TAB = "tab"
    }
}
