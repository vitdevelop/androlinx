package dev.androlinx

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.Switch
import android.widget.TextView

/**
 * The app's small design system. Screens are built in code from these
 * pieces (there are no layout files): cards on a plain background, pill
 * buttons, round icon buttons for call controls, rows with an avatar.
 * Colours come from res/values/colors.xml and its night variant.
 */
fun Context.dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

fun Context.tint(id: Int): Int = getColor(id)

fun Context.text(s: CharSequence, size: Float = 15f, bold: Boolean = false, dim: Boolean = false): TextView = TextView(this).apply {
    text = s
    textSize = size
    setTextColor(tint(if (dim) R.color.dim else R.color.text))
    if (bold) typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    setPadding(0, dp(2), 0, dp(2))
}

/** Small heading above a group of cards. */
fun Context.section(s: String): TextView = text(s.uppercase(), 12f, bold = true, dim = true).apply {
    letterSpacing = 0.08f
    setPadding(dp(4), dp(20), 0, dp(6))
}

private fun shape(color: Int, radius: Float, stroke: Int = 0, strokeColor: Int = 0) = GradientDrawable().apply {
    setColor(color)
    cornerRadius = radius
    if (stroke > 0) setStroke(stroke, strokeColor)
}

/** The grey laid over a control while it is pressed. */
const val PRESSED = 0x40808080

/**
 * A background that darkens evenly, in the control's own shape, while it is
 * pressed. (A ripple grows as a circle from the finger and, part way, looks
 * like a highlight that was cut off.)
 */
fun pressedState(normal: android.graphics.drawable.Drawable?, overlay: android.graphics.drawable.Drawable): android.graphics.drawable.Drawable =
    android.graphics.drawable.StateListDrawable().apply {
        setExitFadeDuration(160)
        val pressed = if (normal == null) overlay else android.graphics.drawable.LayerDrawable(arrayOf(normal.constantState?.newDrawable()?.mutate() ?: normal, overlay))
        addState(intArrayOf(android.R.attr.state_pressed), pressed)
        addState(intArrayOf(), normal ?: android.graphics.drawable.ColorDrawable(0))
    }

private fun pressable(color: Int, radius: Float, stroke: Int = 0, strokeColor: Int = 0) =
    pressedState(shape(color, radius, stroke, strokeColor), shape(PRESSED, radius))

fun Context.pressableOval(color: Int?) = pressedState(color?.let { oval(it) }, oval(PRESSED))

private fun oval(color: Int) = GradientDrawable().apply {
    shape = GradientDrawable.OVAL
    setColor(color)
}

/**
 * Makes a tap felt: the view sinks a little and dims while the finger is on
 * it and springs back on release. Used on everything that can be pressed, on
 * top of the ripple, which alone is easy to miss on small or coloured buttons.
 */
@android.annotation.SuppressLint("ClickableViewAccessibility")
fun <T : View> T.pressEffect(depth: Float = 0.94f): T = apply {
    setOnTouchListener { v, ev ->
        when (ev.actionMasked) {
            android.view.MotionEvent.ACTION_DOWN ->
                v.animate().scaleX(depth).scaleY(depth).alpha(0.75f).setDuration(60).start()
            android.view.MotionEvent.ACTION_UP, android.view.MotionEvent.ACTION_CANCEL ->
                v.animate().scaleX(1f).scaleY(1f).alpha(1f).setDuration(140).start()
        }
        false
    }
}

/**
 * Runs `action` on a tap, a moment later: most actions rebuild the screen,
 * and a control removed in the middle of its press would show the pressed
 * look cut short.
 */
fun View.onTap(action: () -> Unit) {
    setOnClickListener { postDelayed(action, 130) }
}

/**
 * A round key of a phone keypad: the digit, its letters under it. Used for
 * dialing and for key tones during a call, so that both look the same.
 */
fun Context.dialKey(k: Char, sub: String, onLong: (() -> Unit)? = null, onPress: () -> Unit): View {
    val face = column().apply {
        gravity = Gravity.CENTER
        addView(text(k.toString(), 26f).apply { gravity = Gravity.CENTER; setPadding(0, 0, 0, 0) })
        addView(text(sub, 10f, dim = true).apply { gravity = Gravity.CENTER; setPadding(0, 0, 0, 0); letterSpacing = 0.1f })
        background = pressableOval(tint(R.color.surface2))
        isClickable = true
        isHapticFeedbackEnabled = true
        pressEffect(0.9f)
        // At once: a key must keep up with fast typing, and it rebuilds nothing.
        setOnClickListener {
            it.performHapticFeedback(android.view.HapticFeedbackConstants.KEYBOARD_TAP)
            onPress()
        }
        if (onLong != null) setOnLongClickListener {
            onLong()
            true
        }
    }
    return LinearLayout(this).apply {
        gravity = Gravity.CENTER
        addView(face, LinearLayout.LayoutParams(dp(72), dp(72)))
        layoutParams = LinearLayout.LayoutParams(dp(96), ViewGroup.LayoutParams.WRAP_CONTENT)
    }
}

/** The letters printed under the digits of a phone keypad. */
val KEY_LETTERS = mapOf('2' to "ABC", '3' to "DEF", '4' to "GHI", '5' to "JKL", '6' to "MNO", '7' to "PQRS", '8' to "TUV", '9' to "WXYZ")

enum class Btn { PRIMARY, TONAL, DANGER, TEXT, OUTLINE }

fun Context.button(label: String, kind: Btn = Btn.TONAL, onClick: () -> Unit): TextView = TextView(this).apply {
    text = label
    textSize = 15f
    typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    gravity = Gravity.CENTER
    minHeight = dp(44)
    setPadding(dp(20), dp(8), dp(20), dp(8))
    // Far larger than any button: the ends stay half circles whatever the
    // height (two lines of text, a larger font).
    val r = dp(500).toFloat()
    when (kind) {
        Btn.PRIMARY -> {
            background = pressable(tint(R.color.accent), r)
            setTextColor(tint(R.color.on_accent))
        }
        Btn.DANGER -> {
            background = pressable(tint(R.color.danger), r)
            setTextColor(tint(R.color.on_accent))
        }
        Btn.TONAL -> {
            background = pressable(tint(R.color.surface2), r)
            setTextColor(tint(R.color.text))
        }
        Btn.OUTLINE -> {
            background = pressable(0, r, dp(1), tint(R.color.outline))
            setTextColor(tint(R.color.text))
        }
        Btn.TEXT -> {
            background = pressable(0, r)
            setTextColor(tint(R.color.accent))
            setPadding(dp(12), dp(8), dp(12), dp(8))
        }
    }
    isClickable = true
    isFocusable = true
    onTap(onClick)
    pressEffect()
}

fun Context.row(vararg views: View): LinearLayout = LinearLayout(this).apply {
    orientation = LinearLayout.HORIZONTAL
    // Without this a two-line label is aligned by its first baseline to the
    // button beside it and its second line gets cut off.
    isBaselineAligned = false
    gravity = Gravity.CENTER_VERTICAL
    for (v in views) addView(v)
}

fun Context.column(pad: Int = 0): LinearLayout = LinearLayout(this).apply {
    orientation = LinearLayout.VERTICAL
    setPadding(dp(pad), dp(pad), dp(pad), dp(pad))
}

/** A rounded surface holding one topic. */
fun Context.card(vararg views: View): LinearLayout = column(16).apply {
    background = shape(tint(R.color.surface), dp(20).toFloat())
    for (v in views) addView(v)
    layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(10) }
}

fun Context.icon(res: Int, color: Int = tint(R.color.text), size: Int = 24): ImageView = ImageView(this).apply {
    setImageResource(res)
    imageTintList = ColorStateList.valueOf(color)
    layoutParams = LinearLayout.LayoutParams(dp(size), dp(size))
}

/** Round icon button with an optional label under it: the call controls. */
fun Context.roundButton(
    res: Int, label: String?, bg: Int = tint(R.color.surface2), fg: Int = tint(R.color.text), size: Int = 64, onClick: () -> Unit,
): LinearLayout = column().apply {
    gravity = Gravity.CENTER_HORIZONTAL
    val circle = ImageView(this@roundButton).apply {
        setImageResource(res)
        imageTintList = ColorStateList.valueOf(fg)
        val pad = dp(size) * 28 / 100
        setPadding(pad, pad, pad, pad)
        background = pressableOval(bg)
        contentDescription = label
        isClickable = true
        isFocusable = true
        onTap(onClick)
        pressEffect(0.9f)
    }
    addView(circle, LinearLayout.LayoutParams(dp(size), dp(size)))
    if (label != null) {
        addView(text(label, 12f, dim = true).apply {
            gravity = Gravity.CENTER
            setPadding(0, dp(6), 0, 0)
        })
    }
}

/** A wide pill with an icon and a label: the one main action of a screen (ending a call). */
fun Context.pillButton(res: Int, label: String, bg: Int, fg: Int, onClick: () -> Unit): LinearLayout = row(
    icon(res, fg, 24),
    text(label, 16f, bold = true).apply { setTextColor(fg) }.startMargin(10),
).apply {
    gravity = Gravity.CENTER
    minimumHeight = dp(56)
    setPadding(dp(24), dp(8), dp(24), dp(8))
    background = pressable(bg, dp(500).toFloat())
    contentDescription = label
    isClickable = true
    isFocusable = true
    onTap(onClick)
    pressEffect(0.96f)
}

/** A plain icon that can be tapped (toolbar actions). */
fun Context.iconButton(res: Int, description: String, onClick: () -> Unit): ImageView = icon(res).apply {
    val p = dp(10)
    setPadding(p, p, p, p)
    layoutParams = LinearLayout.LayoutParams(dp(44), dp(44))
    background = pressableOval(null)
    contentDescription = description
    isClickable = true
    isFocusable = true
    onTap(onClick)
    pressEffect()
}

private val avatarColors = intArrayOf(
    0xFF3B7DD8.toInt(), 0xFF8E5BD0.toInt(), 0xFFD0603B.toInt(), 0xFF2A9D8F.toInt(), 0xFFB7791F.toInt(), 0xFFC2557A.toInt(),
)

/** Circle with the first letter of a name; a person icon for bare numbers. */
fun Context.avatar(name: String, size: Int = 40): View {
    val first = name.trim().firstOrNull { it.isLetter() }
    val v: View = if (first == null) {
        ImageView(this).apply {
            setImageResource(R.drawable.ic_person)
            imageTintList = ColorStateList.valueOf(tint(R.color.dim))
            val p = dp(size) / 4
            setPadding(p, p, p, p)
        }
    } else {
        TextView(this).apply {
            text = first.uppercase()
            textSize = size * 0.42f
            gravity = Gravity.CENTER
            setTextColor(-1)
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        }
    }
    v.background = oval(if (first == null) tint(R.color.surface2) else avatarColors[(name.hashCode() and 0x7fffffff) % avatarColors.size])
    v.layoutParams = LinearLayout.LayoutParams(dp(size), dp(size))
    return v
}

/** Small coloured dot: a device's connection state. */
fun Context.dot(color: Int): View = View(this).apply {
    background = oval(color)
    layoutParams = LinearLayout.LayoutParams(dp(10), dp(10)).apply { marginEnd = dp(12) }
}

/** Title, explanation and a switch on the right. */
fun Context.switchRow(title: String, sub: String?, checked: Boolean, onChange: (Boolean) -> Unit): LinearLayout {
    val texts = column().apply {
        addView(text(title, 16f))
        if (sub != null) addView(text(sub, 13f, dim = true))
    }
    val sw = Switch(this).apply {
        isChecked = checked
        setOnCheckedChangeListener { _, on -> onChange(on) }
    }
    return row(texts.weight(), sw).apply {
        setPadding(0, dp(8), 0, dp(8))
        setOnClickListener { sw.toggle() }
    }
}

/** Screen title with an optional back arrow and actions on the right. */
fun Context.toolbar(title: String, onBack: (() -> Unit)? = null, vararg actions: View): LinearLayout {
    val r = row()
    if (onBack != null) r.addView(iconButton(R.drawable.ic_back, "Back", onBack))
    r.addView(text(title, 24f, bold = true).apply { setPadding(dp(4), 0, 0, 0) }.weight())
    for (a in actions) r.addView(a)
    r.setPadding(0, dp(8), 0, dp(4))
    return r
}

fun <T : View> T.weight(w: Float = 1f): T = apply {
    layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, w)
}

fun <T : View> T.topMargin(dpValue: Int): T = apply {
    val lp = (layoutParams as? LinearLayout.LayoutParams)
        ?: LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
    lp.topMargin = context.dp(dpValue)
    layoutParams = lp
}

fun <T : View> T.startMargin(dpValue: Int): T = apply {
    val lp = (layoutParams as? LinearLayout.LayoutParams)
        ?: LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT)
    lp.marginStart = context.dp(dpValue)
    layoutParams = lp
}

/**
 * Puts a screen's content on the window: clear of the system bars, and not
 * wider than a comfortable column on tablets.
 */
fun android.app.Activity.setScreen(content: View, scroll: Boolean, onRefresh: (() -> Unit)? = null) {
    var inner: View = if (scroll) android.widget.ScrollView(this).apply {
        addView(content)
        // Room under the last control, so that it does not sit on the edge.
        content.setPadding(content.paddingLeft, content.paddingTop, content.paddingRight, content.paddingBottom + dp(24))
    } else content
    if (onRefresh != null) inner = refreshable(inner, onRefresh)
    val width = minOf(resources.displayMetrics.widthPixels, dp(640))
    setContentView(android.widget.FrameLayout(this).apply {
        fitsSystemWindows = true
        addView(inner, android.widget.FrameLayout.LayoutParams(width, ViewGroup.LayoutParams.MATCH_PARENT, Gravity.CENTER_HORIZONTAL))
    })
}

/**
 * Pull down to refresh. The spinner stays for a moment so that the pull is
 * seen to have done something even when nothing changes.
 */
fun Context.refreshable(child: View, onRefresh: () -> Unit): View =
    androidx.swiperefreshlayout.widget.SwipeRefreshLayout(this).apply {
        setColorSchemeColors(tint(R.color.accent))
        setProgressBackgroundColorSchemeColor(tint(R.color.surface))
        addView(child, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        setOnRefreshListener {
            onRefresh()
            postDelayed({ isRefreshing = false }, 1200)
        }
    }
