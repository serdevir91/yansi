package com.erdevirlabs.yansi

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.app.Activity
import android.content.Intent
import android.graphics.Path
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.util.DisplayMetrics
import android.view.Display
import android.view.KeyEvent
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/** Remote control of this phone (GitHub build). */
object Control {
    const val SUPPORTED = true
    fun enabled() = HostBridge.control != null
    fun openSettings(a: Activity) {
        try { a.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) } catch (_: Exception) {}
    }
}

/**
 * Turns a viewer's mouse and keyboard into touches, system buttons and text. Calls come only
 * from the Rust host, which accepts paired devices while the screen is shared.
 */
class ControlService : AccessibilityService(), RemoteControl {
    private val main = Handler(Looper.getMainLooper())

    override fun onServiceConnected() { HostBridge.control = this; HostBridge.call(13, 0, 0, 0f, 0f, null) }
    override fun onUnbind(i: Intent?): Boolean { HostBridge.control = null; HostBridge.call(13, 0, 0, 0f, 0f, null); return false }
    override fun onAccessibilityEvent(e: AccessibilityEvent?) {}
    override fun onInterrupt() {}

    // ---- touch ----

    /** What the finger still has to do, in order. */
    private sealed class Step {
        class Down(val x: Float, val y: Float) : Step()
        class Move(val x: Float, val y: Float) : Step()
        class Up(val x: Float, val y: Float) : Step()
        class Swipe(val x: Float, val y: Float, var dx: Float, var dy: Float) : Step()
    }

    private val steps = ArrayDeque<Step>()
    /** The finger on the screen, and where it is. */
    private var stroke: GestureDescription.StrokeDescription? = null
    private var fx = 0f
    private var fy = 0f
    private var busy = false
    private var held = false
    private var px = 0f
    private var py = 0f
    private var mods = 0

    @Suppress("DEPRECATION")
    private fun screen(): DisplayMetrics = DisplayMetrics().also {
        (getSystemService(DISPLAY_SERVICE) as android.hardware.display.DisplayManager).getDisplay(Display.DEFAULT_DISPLAY).getRealMetrics(it)
    }

    override fun move(x: Float, y: Float) { main.post {
        val m = screen()
        px = x * (m.widthPixels - 1); py = y * (m.heightPixels - 1)
        if (held) {
            // Only the newest position matters while a gesture piece is still running.
            if (steps.lastOrNull() is Step.Move) steps.removeLast()
            steps.addLast(Step.Move(px, py)); next()
        }
    } }

    override fun button(button: Int, down: Boolean) { main.post {
        when (button) {
            Native.BTN_LEFT -> if (down != held) {
                held = down
                steps.addLast(if (down) Step.Down(px, py) else Step.Up(px, py)); next()
            }
            Native.BTN_RIGHT, Native.BTN_BACK -> if (down) performGlobalAction(GLOBAL_ACTION_BACK)
            Native.BTN_MIDDLE -> if (down) performGlobalAction(GLOBAL_ACTION_HOME)
            Native.BTN_FORWARD -> if (down) performGlobalAction(GLOBAL_ACTION_RECENTS)
        }
    } }

    override fun scroll(dx: Float, dy: Float, pixels: Boolean) { main.post {
        if (held) return@post
        val k = if (pixels) 1.5f else screen().density * 28
        val last = steps.lastOrNull()
        if (last is Step.Swipe) { last.dx += dx * k; last.dy += dy * k } else steps.addLast(Step.Swipe(px, py, dx * k, dy * k))
        // Collect a few wheel steps into one swipe.
        main.postDelayed({ next() }, 30)
    } }

    /** Run the next step, one gesture piece at a time: the finger stays down between pieces. */
    private fun next() {
        if (busy) return
        val s = steps.removeFirstOrNull() ?: return
        val g: GestureDescription.StrokeDescription
        when (s) {
            is Step.Down -> {
                fx = s.x; fy = s.y
                g = GestureDescription.StrokeDescription(line(s.x, s.y, s.x, s.y), 0, 1, true)
                stroke = g
            }
            is Step.Move, is Step.Up -> {
                val cur = stroke ?: return next()
                val (x, y) = if (s is Step.Move) Pair(s.x, s.y) else (s as Step.Up).let { Pair(it.x, it.y) }
                val up = s is Step.Up
                g = cur.continueStroke(line(fx, fy, x, y), 0, if (up && x == fx && y == fy) 1 else 16, !up)
                fx = x; fy = y
                stroke = if (up) null else g
            }
            is Step.Swipe -> {
                val m = screen()
                val x = (s.x + s.dx).coerceIn(1f, m.widthPixels - 2f)
                val y = (s.y + s.dy).coerceIn(1f, m.heightPixels - 2f)
                if (Math.abs(x - s.x) < 2 && Math.abs(y - s.y) < 2) return next()
                g = GestureDescription.StrokeDescription(line(s.x, s.y, x, y), 0, 120, false)
            }
        }
        busy = true
        val ok = dispatchGesture(GestureDescription.Builder().addStroke(g).build(), object : GestureResultCallback() {
            override fun onCompleted(d: GestureDescription?) { busy = false; next() }
            // Somebody touched the phone itself: let go until the next press.
            override fun onCancelled(d: GestureDescription?) { busy = false; stroke = null; next() }
        }, main)
        if (!ok) { busy = false; stroke = null; next() }
    }

    private fun line(x0: Float, y0: Float, x1: Float, y1: Float) = Path().apply { moveTo(x0, y0); lineTo(x1, y1) }

    override fun releaseAll() { main.post {
        mods = 0
        if (held) { held = false; steps.addLast(Step.Up(px, py)); next() }
    } }

    // ---- keys and text ----

    override fun key(code: Int, down: Boolean) { main.post {
        val mod = when (code) { 55, 54, 59, 62 -> 1; 56, 60 -> 2; 58, 61 -> 4; else -> 0 }
        if (mod != 0) { mods = if (down) mods or mod else mods and mod.inv(); return@post }
        if (!down) return@post
        if (mods and 1 != 0) { shortcut(code); return@post }
        when (code) {
            53, 0xF002 -> performGlobalAction(GLOBAL_ACTION_BACK)
            0xF003 -> performGlobalAction(GLOBAL_ACTION_HOME)
            0xF004 -> performGlobalAction(GLOBAL_ACTION_RECENTS)
            51 -> edit(KeyEvent.KEYCODE_DEL) { t, a, b -> if (a != b) Triple(t.removeRange(a, b), a, a) else if (a > 0) Triple(t.removeRange(a - 1, a), a - 1, a - 1) else null }
            117 -> edit(KeyEvent.KEYCODE_FORWARD_DEL) { t, a, b -> if (a != b) Triple(t.removeRange(a, b), a, a) else if (a < t.length) Triple(t.removeRange(a, a + 1), a, a) else null }
            36, 76 -> enter()
            48 -> edit(KeyEvent.KEYCODE_TAB) { t, a, b -> Triple(t.replaceRange(a, b, "\t"), a + 1, a + 1) }
            123 -> edit(KeyEvent.KEYCODE_DPAD_LEFT) { t, a, _ -> (a - 1).coerceAtLeast(0).let { Triple(t, it, it) } }
            124 -> edit(KeyEvent.KEYCODE_DPAD_RIGHT) { t, _, b -> (b + 1).coerceAtMost(t.length).let { Triple(t, it, it) } }
            126 -> send(KeyEvent.KEYCODE_DPAD_UP)
            125 -> send(KeyEvent.KEYCODE_DPAD_DOWN)
            115 -> edit(KeyEvent.KEYCODE_MOVE_HOME) { t, _, _ -> Triple(t, 0, 0) }
            119 -> edit(KeyEvent.KEYCODE_MOVE_END) { t, _, _ -> Triple(t, t.length, t.length) }
            72 -> volume(true)
            73 -> volume(false)
        }
    } }

    private fun volume(up: Boolean) = (getSystemService(AUDIO_SERVICE) as android.media.AudioManager)
        .adjustSuggestedStreamVolume(if (up) 1 else -1, android.media.AudioManager.USE_DEFAULT_STREAM_TYPE, android.media.AudioManager.FLAG_SHOW_UI)

    private fun field(): AccessibilityNodeInfo? = findFocus(AccessibilityNodeInfo.FOCUS_INPUT)

    private fun shortcut(code: Int) {
        val f = field() ?: return
        when (code) {
            0 -> f.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, selection(0, f.text?.length ?: 0))
            8 -> f.performAction(AccessibilityNodeInfo.ACTION_COPY)
            9 -> f.performAction(AccessibilityNodeInfo.ACTION_PASTE)
            7 -> f.performAction(AccessibilityNodeInfo.ACTION_CUT)
        }
    }

    private fun selection(a: Int, b: Int) = Bundle().apply {
        putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, a)
        putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, b)
    }

    /** Android 13+: type like a keyboard does. */
    private fun send(key: Int): Boolean {
        if (Build.VERSION.SDK_INT < 33) return false
        val c = inputMethod?.currentInputConnection ?: return false
        val t = android.os.SystemClock.uptimeMillis()
        c.sendKeyEvent(KeyEvent(t, t, KeyEvent.ACTION_DOWN, key, 0))
        c.sendKeyEvent(KeyEvent(t, t, KeyEvent.ACTION_UP, key, 0))
        return true
    }

    /** Key press, or on older phones the same change made to the text field itself. */
    private fun edit(key: Int, change: (String, Int, Int) -> Triple<String, Int, Int>?) {
        if (send(key)) return
        val f = field() ?: return
        val t = if (f.isShowingHintText) "" else f.text?.toString() ?: ""
        val a = f.textSelectionStart.let { if (it < 0) t.length else it.coerceAtMost(t.length) }
        val b = f.textSelectionEnd.let { if (it < 0) t.length else it.coerceAtMost(t.length) }
        val (nt, na, nb) = change(t, minOf(a, b), maxOf(a, b)) ?: return
        if (nt != t) f.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, nt)
        })
        f.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, selection(na, nb))
    }

    private fun enter() {
        if (Build.VERSION.SDK_INT >= 33) {
            val im = inputMethod
            val c = im?.currentInputConnection
            val info = im?.currentInputEditorInfo
            if (c != null && info != null) {
                val action = info.imeOptions and android.view.inputmethod.EditorInfo.IME_MASK_ACTION
                val noAction = info.imeOptions and android.view.inputmethod.EditorInfo.IME_FLAG_NO_ENTER_ACTION != 0
                // Search, Go, Send...: what Enter on the phone's own keyboard would do.
                if (!noAction && action > android.view.inputmethod.EditorInfo.IME_ACTION_NONE) c.performEditorAction(action) else send(KeyEvent.KEYCODE_ENTER)
                return
            }
        }
        if (Build.VERSION.SDK_INT >= 30 && field()?.let { !it.isMultiLine && it.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id) } == true) return
        text("\n")
    }

    override fun text(s: String) { main.post {
        if (s == "\n" && field()?.isMultiLine == false) { if (Build.VERSION.SDK_INT >= 33) enter(); return@post }
        if (Build.VERSION.SDK_INT >= 33) inputMethod?.currentInputConnection?.let { it.commitText(s, 1, null); return@post }
        edit(-1) { t, a, b -> Triple(t.replaceRange(a, b, s), a + s.length, a + s.length) }
    } }

    override fun toggleKeyboard() { main.post {
        val k = softKeyboardController
        k.showMode = if (k.showMode == SHOW_MODE_HIDDEN) SHOW_MODE_AUTO else SHOW_MODE_HIDDEN
    } }
}
