package org.oneios.companion.ui

import android.app.Activity
import android.content.Context
import android.graphics.Typeface
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.widget.SwitchCompat
import org.oneios.companion.R

/** One UI's page parts: a grey heading over a rounded card, and the card's rows with a line between them. */
internal fun Context.dp(v: Int): Int = (v * resources.displayMetrics.density + 0.5f).toInt()

private fun Context.themeColor(attr: Int): Int {
    val a = obtainStyledAttributes(intArrayOf(attr))
    try { return a.getColor(0, 0) } finally { a.recycle() }
}

internal fun Context.text(s: CharSequence, sizeSp: Float, secondary: Boolean = false, mono: Boolean = false): TextView = TextView(this).apply {
    text = s
    textSize = sizeSp
    setTextColor(if (secondary) context.getColor(R.color.text_secondary) else context.themeColor(android.R.attr.textColorPrimary))
    if (mono) typeface = Typeface.MONOSPACE
}

internal fun Context.column(): LinearLayout = LinearLayout(this).apply {
    orientation = LinearLayout.VERTICAL
    layoutParams = ViewGroup.LayoutParams(-1, -2)
}

/** A heading and its card; returns the card, to be filled with rows. */
internal fun LinearLayout.section(title: String?): LinearLayout {
    if (title != null) addView(context.text(title, 14f, secondary = true).apply {
        setTypeface(typeface, Typeface.BOLD)
        isAccessibilityHeading = true
        setPadding(context.dp(18), context.dp(18), context.dp(18), context.dp(8))
    })
    val card = context.column().apply { setBackgroundResource(R.drawable.card_bg); clipToOutline = true }
    addView(card, LinearLayout.LayoutParams(-1, -2).apply { if (title == null) topMargin = context.dp(12) })
    return card
}

private fun LinearLayout.line() {
    if (childCount > 0) addView(View(context).apply { setBackgroundColor(context.getColor(R.color.divider)) },
        LinearLayout.LayoutParams(-1, context.dp(1)).apply { marginStart = context.dp(18); marginEnd = context.dp(18) })
}

private fun LinearLayout.base(title: String, summary: String?, onClick: (() -> Unit)?): LinearLayout {
    line()
    val row = LinearLayout(context).apply {
        gravity = Gravity.CENTER_VERTICAL
        minimumHeight = context.dp(56)
        setPadding(context.dp(18), context.dp(12), context.dp(18), context.dp(12))
        if (onClick != null) {
            val a = context.obtainStyledAttributes(intArrayOf(android.R.attr.selectableItemBackground))
            background = a.getDrawable(0)
            a.recycle()
            setOnClickListener { onClick() }
        }
    }
    row.addView(context.column().apply {
        addView(context.text(title, 18f))
        if (!summary.isNullOrEmpty()) addView(context.text(summary, 14f, secondary = true).apply { setPadding(0, context.dp(2), 0, 0) })
    }, LinearLayout.LayoutParams(0, -2, 1f))
    addView(row, LinearLayout.LayoutParams(-1, -2))
    return row
}

/** A row; one that opens something shows a chevron, one with [action] a text button of its own. */
internal fun LinearLayout.row(
    title: String, summary: String? = null, chevron: Boolean = false,
    action: String? = null, onAction: (() -> Unit)? = null, onClick: (() -> Unit)? = null,
): LinearLayout {
    val row = base(title, summary, onClick)
    if (chevron) row.addView(ImageView(context).apply {
        setImageResource(R.drawable.chevron)
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }, LinearLayout.LayoutParams(context.dp(20), context.dp(20)).apply { marginStart = context.dp(12) })
    if (action != null && onAction != null) row.addView(context.text(action, 15f).apply {
        setTextColor(context.themeColor(android.R.attr.colorPrimary))
        gravity = Gravity.CENTER
        minHeight = context.dp(48)
        contentDescription = "$action $title"
        setPadding(context.dp(16), 0, 0, 0)
        setOnClickListener { onAction() }
    })
    return row
}

/** A row that is one switch. [onChange] is told only what the user does. */
internal fun LinearLayout.switchRow(title: String, summary: String?, on: Boolean, enabled: Boolean = true, onChange: (Boolean) -> Unit): SwitchCompat {
    val s = SwitchCompat(context).apply { isChecked = on; isEnabled = enabled; contentDescription = title }
    s.setOnCheckedChangeListener { _, v -> onChange(v) }
    base(title, summary, if (enabled) ({ s.toggle() }) else null)
        .addView(s, LinearLayout.LayoutParams(-2, -2).apply { marginStart = context.dp(12) })
    return s
}

/** Small print under a card. */
internal fun LinearLayout.note(s: String): TextView = context.text(s, 13f, secondary = true).apply {
    setPadding(context.dp(18), context.dp(10), context.dp(18), context.dp(4))
}.also { addView(it) }

internal fun Activity.confirm(title: String, message: String, yes: String, onYes: () -> Unit) {
    AlertDialog.Builder(this).setTitle(title).setMessage(message)
        .setPositiveButton(yes) { _, _ -> onYes() }.setNegativeButton("Cancel", null).show()
}

internal fun Activity.info(title: String, message: String) {
    AlertDialog.Builder(this).setTitle(title).setMessage(message).setPositiveButton("OK", null).show()
}

internal fun Activity.input(title: String, hint: String, initial: String, onOk: (String) -> Unit) {
    val field = EditText(this).apply {
        setText(initial)
        this.hint = hint
        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        setSingleLine(true)
    }
    val box = column().apply { setPadding(dp(24), dp(8), dp(24), 0); addView(field) }
    AlertDialog.Builder(this).setTitle(title).setView(box)
        .setPositiveButton("OK") { _, _ -> onOk(field.text.toString()) }.setNegativeButton("Cancel", null).show()
}

internal fun Activity.choose(title: String, items: List<String>, checked: Int, onPick: (Int) -> Unit) {
    AlertDialog.Builder(this).setTitle(title).setNegativeButton("Cancel", null)
        .setSingleChoiceItems(items.toTypedArray(), checked) { d, i -> d.dismiss(); onPick(i) }.show()
}

/** Runs [job] on a thread and hands its result to [done] on the main thread (not after the screen is gone). */
internal class Work(private val activity: Activity) {
    fun <T> io(job: () -> T, done: (Result<T>) -> Unit) {
        Thread {
            val r = runCatching(job)
            activity.runOnUiThread { if (!activity.isFinishing && !activity.isDestroyed) done(r) }
        }.start()
    }
}

internal interface Page {
    val title: String
    val view: View

    /** Called every time the page is shown. */
    fun onShow() {}

    /** Called when its screen goes to the background. */
    fun onHide() {}
}
