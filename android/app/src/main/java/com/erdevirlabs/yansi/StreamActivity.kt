package com.erdevirlabs.yansi

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.pm.ActivityInfo
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.text.InputType
import android.util.TypedValue
import android.view.Choreographer
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.VelocityTracker
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import org.json.JSONObject
import kotlin.math.abs
import kotlin.math.hypot

class StreamActivity : Activity() {
    private lateinit var store: Store
    private val ui = Handler(Looper.getMainLooper())
    @Volatile private var handle = 0L
    private var decoder: Decoder? = null
    private var surfaceReady = false
    private var hostName = ""

    private lateinit var root: FrameLayout
    private lateinit var video: VideoLayer
    private lateinit var input: InputView
    private lateinit var cursor: CursorOverlay
    private lateinit var toolbar: LinearLayout
    private lateinit var handleBar: TextView
    private lateinit var keysBar: HorizontalScrollView
    private lateinit var statsView: TextView
    private lateinit var modeButton: TextView
    private lateinit var keyboardButton: TextView
    private lateinit var fitButton: TextView
    private lateinit var rotateButton: TextView
    private var keyboardShown = false
    /** The other side is an Android phone or tablet. */
    private var phone = false
    private val phoneOnly = ArrayList<View>()
    private val computerOnly = ArrayList<View>()
    private var picW = 0
    private var picH = 0
    private lateinit var connecting: LinearLayout
    private var ticks = 0
    private var relayWarned = false
    private var pathLabel = ""
    private var imeSeen = false
    private var showStats = false
    private val latched = LinkedHashSet<Int>()
    private val modButtons = HashMap<Int, TextView>()

    // cursor in host-normalized coordinates (trackpad mode + overlay)
    private var cx = 0.5f
    private var cy = 0.5f
    private var lastClip: String? = null

    private fun dp(v: Float) = TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, resources.displayMetrics)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = Store(this)
        // Android 16 no longer calls onBackPressed.
        if (Build.VERSION.SDK_INT >= 33) onBackInvokedDispatcher.registerOnBackInvokedCallback(android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT) { back() }
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        applyOrientation()
        val addr = intent.getStringExtra("addr") ?: return finish()
        val key = intent.getStringExtra("key") ?: return finish()
        val dev = intent.getStringExtra("deviceId") ?: return finish()
        hostName = intent.getStringExtra("name") ?: addr
        val remoteId = intent.getStringExtra("remoteId") ?: ""

        root = FrameLayout(this).apply { setBackgroundColor(Color.BLACK) }
        video = VideoLayer(this)
        root.addView(video, FrameLayout.LayoutParams(-1, -1))
        cursor = CursorOverlay(this)
        root.addView(cursor, FrameLayout.LayoutParams(-1, -1))
        input = InputView(this)
        root.addView(input, FrameLayout.LayoutParams(-1, -1))
        buildToolbar()
        buildKeysBar()
        statsView = TextView(this).apply {
            setTextColor(Color.WHITE); textSize = 11f; setBackgroundColor(0xAA000000.toInt())
            setPadding(dp(8f).toInt(), dp(4f).toInt(), dp(8f).toInt(), dp(4f).toInt()); visibility = View.GONE
        }
        root.addView(statsView, FrameLayout.LayoutParams(-2, -2, Gravity.TOP or Gravity.START))
        connecting = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL; gravity = Gravity.CENTER
            setBackgroundColor(0xFF0F1115.toInt())
            addView(android.widget.ProgressBar(this@StreamActivity).apply { isIndeterminate = true })
            addView(TextView(this@StreamActivity).apply {
                text = "Connecting to $hostName"; setTextColor(Color.WHITE); textSize = 18f; gravity = Gravity.CENTER
                setPadding(0, dp(16f).toInt(), 0, dp(4f).toInt())
            })
            addView(TextView(this@StreamActivity).apply {
                text = if (remoteId.isNotEmpty()) "Trying this network first, then the internet" else "On this network"
                setTextColor(0xFF98A0AE.toInt()); textSize = 13f; gravity = Gravity.CENTER
            })
        }
        root.addView(connecting, FrameLayout.LayoutParams(-1, -1))
        setContentView(root)
        goImmersive()
        root.setOnApplyWindowInsetsListener { v, insets ->
            if (Build.VERSION.SDK_INT >= 30) {
                val ime = insets.getInsets(WindowInsets.Type.ime()).bottom
                // Keep the toolbar and picture clear of the camera cutout (portrait top, landscape side).
                val cut = insets.getInsets(WindowInsets.Type.displayCutout())
                v.setPadding(cut.left, cut.top, cut.right, maxOf(ime, cut.bottom))
                // Only follow the keyboard when it closes by itself (back gesture); a hardware
                // keyboard keeps the IME hidden, so the keys bar stays until "Hide".
                if (ime > 0) { keyboardShown = true; keysBar.visibility = View.VISIBLE; imeSeen = true }
                else if (imeSeen) { keyboardShown = false; keysBar.visibility = View.GONE; imeSeen = false }
            }
            insets
        }

        video.surface.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(h: SurfaceHolder) { surfaceReady = true; maybeStart() }
            override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, hgt: Int) {}
            override fun surfaceDestroyed(h: SurfaceHolder) { surfaceReady = false; stopDecoder() }
        })

        Thread {
            val h = Native.connect(addr, remoteId, store.relayUrl, key, dev, store.bitrateMbps * 1000, store.remoteMbps * 1000, store.fps, store.fec)
            ui.post {
                if (h == 0L) {
                    Toast.makeText(this, "Could not connect: " + Native.lastError(), Toast.LENGTH_LONG).show()
                    finish()
                } else if (ended || isFinishing) {
                    Native.close(h)
                } else {
                    handle = h
                    store.sessions = store.sessions + 1 // review prompt milestone
                    root.removeView(connecting)
                    video.setHostSize(Native.width(h), Native.height(h))
                    maybeStart()
                    showToolbar()
                    ui.postDelayed(tick, 500)
                }
            }
        }.start()

        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        cm.addPrimaryClipChangedListener { pushPhoneClipboard() }
    }

    private fun maybeStart() {
        if (handle == 0L || !surfaceReady || decoder != null) return
        decoder = Decoder(handle, video.surface.holder.surface, { w, h -> ui.post { pictureSize(w, h) } }) { ui.post { disconnect("Connection to $hostName was lost.") } }.also { it.start() }
        Native.requestKeyframe(handle)
    }

    /** Size of the decoded picture; it changes when a shared phone is turned. */
    private fun pictureSize(w: Int, h: Int) {
        if (handle == 0L || (w == picW && h == picH)) return
        val turned = picW > 0 && (w > h) != (picW > picH)
        picW = w; picH = h
        if (turned) video.resetZoom()
        video.setHostSize(w, h)
        followPicture()
    }

    /** A shared phone decides the orientation: portrait picture, portrait screen. */
    private fun followPicture() {
        if (!phone || picW == 0) return
        requestedOrientation = if (picH > picW) ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT else ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
    }

    private fun setPhone() {
        if (phone) return
        phone = true
        phoneOnly.forEach { it.visibility = View.VISIBLE }
        keyboardButton.text = "Keyboard"
        computerOnly.forEach { it.visibility = View.GONE }
        followPicture()
    }

    private fun stopDecoder() {
        decoder?.let { it.running = false; it.join(500) }
        decoder = null
    }

    private var ended = false

    /** Also runs when Android finishes the activity itself: the session must close either way. */
    private fun disconnect(msg: String? = null) {
        if (ended) return
        ended = true
        ui.removeCallbacksAndMessages(null)
        val h = handle
        handle = 0
        stopDecoder()
        if (h != 0L) { Native.releaseAll(h); Native.close(h) }
        if (msg != null) Toast.makeText(this, msg, Toast.LENGTH_LONG).show()
        finish()
    }

    override fun onStop() {
        super.onStop()
        // Leaving the app ends the session (the other device stops streaming).
        if (!isChangingConfigurations) disconnect()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) { goImmersive(); pushPhoneClipboard() } else if (handle != 0L) Native.releaseAll(handle)
    }

    @Deprecated("Deprecated in Java")
    @android.annotation.SuppressLint("GestureBackNavigation") // API 33+ uses OnBackInvokedCallback
    override fun onBackPressed() = back()

    private fun back() {
        if (keyboardShown) { hideKeyboard(); return }
        if (toolbar.visibility != View.VISIBLE) { showToolbar(); return }
        disconnect()
    }

    private fun goImmersive() {
        if (Build.VERSION.SDK_INT >= 30) {
            window.setDecorFitsSystemWindows(false)
            window.insetsController?.let {
                it.hide(WindowInsets.Type.systemBars())
                it.systemBarsBehavior = WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            }
        } else {
            @Suppress("DEPRECATION")
            window.decorView.systemUiVisibility = (View.SYSTEM_UI_FLAG_FULLSCREEN or View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                or View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY or View.SYSTEM_UI_FLAG_LAYOUT_STABLE)
        }
    }

    // ---- periodic: clipboard from the other device, stats ----
    private var lastRx = 0L
    private var lastFrames = 0L
    private var lastDec = 0L
    private val tick = object : Runnable {
        override fun run() {
            val h = handle
            if (h == 0L) return
            if (store.shareClipboard) {
                Native.pollClipboard(h)?.let { t ->
                    if (t != lastClip) {
                        lastClip = t
                        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                        cm.setPrimaryClip(ClipData.newPlainText("Yansi", t))
                    }
                }
            }
            ticks++
            if (ticks % 2 == 0) {
                val s = JSONObject(Native.stats(h))
                pathLabel = s.optString("pathLabel")
                if (s.optBoolean("android")) setPhone()
                if (s.optInt("path") == 2 && !relayWarned) {
                    relayWarned = true
                    toast("Slow relay connection: a direct connection was not possible")
                }
                // Remember the host's remote id so it can be reached from anywhere later.
                val rid = s.optString("remoteId")
                if (rid.isNotEmpty()) {
                    val hosts = store.hosts()
                    hosts.find { it.name == hostName && it.remoteId != rid }?.let { it.remoteId = rid; store.saveHosts(hosts) }
                }
            }
            if (showStats) {
                val s = JSONObject(Native.stats(h))
                val rx = s.optLong("rxBytes")
                val d = decoder
                val frames = d?.framesShown ?: 0
                val dec = d?.decodeUsSum ?: 0
                val n = (frames - lastFrames).coerceAtLeast(0)
                val decMs = if (n > 0) (dec - lastDec) / 1000.0 / n else 0.0
                statsView.text = String.format(
                    "%dx%d  %d fps  %.1f Mbit/s  ping %.1f ms  decode %.1f ms  lost %d  %s",
                    if (picW > 0) picW else Native.width(h), if (picH > 0) picH else Native.height(h), n * 2, (rx - lastRx) * 8 / 0.5 / 1e6,
                    s.optLong("rttUs") / 1000.0, decMs, s.optLong("lost"), s.optString("pathLabel"))
                lastRx = rx; lastFrames = frames; lastDec = dec
            }
            ui.postDelayed(this, 500)
        }
    }

    private fun pushPhoneClipboard() {
        val h = handle
        if (h == 0L || !store.shareClipboard) return
        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val t = try { cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString() } catch (_: Exception) { null }
        if (!t.isNullOrEmpty() && t != lastClip) {
            lastClip = t
            Native.clipboard(h, t)
        }
    }

    // ---- toolbar ----
    private fun pill(text: String, tint: Int = 0x2EFFFFFF, onClick: () -> Unit): TextView = TextView(this).apply {
        this.text = text
        setTextColor(Color.WHITE)
        textSize = 14.5f
        typeface = android.graphics.Typeface.create("sans-serif-medium", android.graphics.Typeface.NORMAL)
        gravity = Gravity.CENTER
        minWidth = dp(44f).toInt()
        setPadding(dp(14f).toInt(), dp(10f).toInt(), dp(14f).toInt(), dp(10f).toInt())
        background = GradientDrawable().apply { cornerRadius = dp(20f); setColor(tint) }
        setOnClickListener { performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP); onClick(); showToolbar() }
        layoutParams = LinearLayout.LayoutParams(-2, -2).apply { setMargins(dp(3f).toInt(), 0, dp(3f).toInt(), 0) }
    }

    private fun buildToolbar() {
        toolbar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(8f).toInt(), dp(6f).toInt(), dp(8f).toInt(), dp(6f).toInt())
            background = GradientDrawable().apply { cornerRadius = dp(28f); setColor(0xEE16181E.toInt()); setStroke(dp(1f).toInt(), 0x22FFFFFF) }
            elevation = dp(6f)
        }
        fun nav(label: String, code: Int) = pill(label) { tapKey(code) }.also { it.visibility = View.GONE; phoneOnly.add(it); toolbar.addView(it) }
        nav("◀ Back", Keys.PHONE_BACK); nav("● Home", Keys.PHONE_HOME); nav("■ Recents", Keys.PHONE_RECENTS)
        // Phone ⌨ = the phone's own keyboard; Computer ⌨ = the computer's on-screen keyboard
        // (Mac Accessibility Keyboard, Windows osk.exe).
        keyboardButton = pill("Phone ⌨", 0xFF4C8DFF.toInt()) { toggleKeyboard() }
        toolbar.addView(keyboardButton)
        fun computer(v: View) { computerOnly.add(v); toolbar.addView(v) }
        computer(pill("Computer ⌨") { toggleHostKeyboard() })
        computer(pill("Copy") { combo(Keys.CMD, 0x08); toast("Copied on the computer") })
        toolbar.addView(pill("Paste") { pushPhoneClipboard(); ui.postDelayed({ combo(Keys.CMD, 0x09) }, 150) })
        modeButton = pill(if (store.trackpad) "Trackpad" else "Touch") {
            store.trackpad = !store.trackpad
            modeButton.text = if (store.trackpad) "Trackpad" else "Touch"
            cursor.invalidate()
            toast(if (store.trackpad) "Trackpad: move the cursor like a laptop touchpad" else "Touch: tap where you want to click")
        }
        toolbar.addView(modeButton)
        fitButton = pill("Fill") { if (video.zoom > 1.01f) video.resetZoom() else video.fill() }
        toolbar.addView(fitButton)
        rotateButton = pill(rotationLabel()) {
            store.orientation = when (store.orientation) { "landscape" -> "portrait"; "portrait" -> "auto"; else -> "landscape" }
            rotateButton.text = rotationLabel()
            applyOrientation()
            toast(Gestures.label(Gestures.ROTATIONS, store.orientation))
        }
        computer(rotateButton)
        toolbar.addView(pill("Stats") { showStats = !showStats; statsView.visibility = if (showStats) View.VISIBLE else View.GONE })
        toolbar.addView(pill("Disconnect", 0x66FF5C5C) { disconnect() })
        val scroll = HorizontalScrollView(this).apply { isHorizontalScrollBarEnabled = false; addView(toolbar) }
        root.addView(scroll, FrameLayout.LayoutParams(-2, -2, Gravity.TOP or Gravity.CENTER_HORIZONTAL).apply { topMargin = dp(10f).toInt() })
        toolbar.tag = scroll
        handleBar = TextView(this).apply {
            text = "• • •"
            setTextColor(0xDDFFFFFF.toInt())
            gravity = Gravity.CENTER
            background = GradientDrawable().apply { cornerRadii = floatArrayOf(0f, 0f, 0f, 0f, dp(14f), dp(14f), dp(14f), dp(14f)); setColor(0x99000000.toInt()) }
            setPadding(dp(26f).toInt(), dp(4f).toInt(), dp(26f).toInt(), dp(6f).toInt())
            setOnClickListener { showToolbar() }
        }
        root.addView(handleBar, FrameLayout.LayoutParams(-2, -2, Gravity.TOP or Gravity.CENTER_HORIZONTAL))
    }

    private val hideToolbar = Runnable {
        (toolbar.tag as View).visibility = View.GONE
        toolbar.visibility = View.GONE
        handleBar.visibility = View.VISIBLE
    }

    private fun showToolbar() {
        toolbar.visibility = View.VISIBLE
        (toolbar.tag as View).visibility = View.VISIBLE
        handleBar.visibility = View.GONE
        ui.removeCallbacks(hideToolbar)
        ui.postDelayed(hideToolbar, 4000)
    }

    private fun rotationLabel() = when (store.orientation) { "portrait" -> "Portrait"; "auto" -> "Auto rotate"; else -> "Landscape" }

    private fun applyOrientation() {
        requestedOrientation = when (store.orientation) {
            "portrait" -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
            "auto" -> ActivityInfo.SCREEN_ORIENTATION_FULL_USER
            else -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        }
    }

    private fun toast(s: String) = Toast.makeText(this, s, Toast.LENGTH_SHORT).show()

    // ---- keyboard ----
    private fun buildKeysBar() {
        val row = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(dp(4f).toInt(), dp(4f).toInt(), dp(4f).toInt(), dp(4f).toInt())
            setBackgroundColor(0xF216181E.toInt())
        }
        fun key(label: String, code: Int) = pill(label) { tapKey(code) }.also { row.addView(it) }
        fun mod(label: String, code: Int) = pill(label) { toggleMod(code) }.also { modButtons[code] = it; row.addView(it) }
        key("Esc", Keys.ESCAPE); key("Tab", Keys.TAB)
        mod("Ctrl", Keys.CONTROL); mod("⌥", Keys.OPTION); mod("⌘", Keys.CMD); mod("⇧", Keys.SHIFT)
        key("←", Keys.LEFT); key("↑", Keys.UP); key("↓", Keys.DOWN); key("→", Keys.RIGHT)
        key("⌫", Keys.DELETE); key("⌦", Keys.FWD_DELETE); key("Enter", Keys.RETURN)
        val fkeys = intArrayOf(0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F)
        for ((i, c) in fkeys.withIndex()) key("F${i + 1}", c)
        row.addView(pill("Hide ⌨") { hideKeyboard() })
        keysBar = HorizontalScrollView(this).apply { isHorizontalScrollBarEnabled = false; addView(row); visibility = View.GONE }
        root.addView(keysBar, FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM))
    }

    private fun toggleMod(code: Int) {
        if (!latched.remove(code)) latched.add(code)
        modButtons[code]?.background = GradientDrawable().apply {
            cornerRadius = dp(18f); setColor(if (code in latched) 0xFF4C8DFF.toInt() else 0x2EFFFFFF)
        }
    }

    private fun clearMods() {
        for (c in latched.toList()) toggleMod(c)
    }

    /** Press a key with the latched modifiers (one-shot). */
    fun tapKey(code: Int) {
        val h = handle
        if (h == 0L) return
        val mods = latched.toList()
        for (m in mods) Native.key(h, m, true)
        Native.key(h, code, true)
        Native.key(h, code, false)
        for (m in mods.reversed()) Native.key(h, m, false)
        if (mods.isNotEmpty()) clearMods()
    }

    private fun combo(mod: Int, code: Int) {
        val h = handle
        if (h == 0L) return
        Native.key(h, mod, true); Native.key(h, code, true); Native.key(h, code, false); Native.key(h, mod, false)
    }

    /** Text from the phone keyboard: layout independent, unless a modifier is latched (shortcut). */
    fun typeText(t: String) {
        val h = handle
        if (h == 0L || t.isEmpty()) return
        if (latched.isNotEmpty()) {
            for (c in t) {
                val k = Keys.forChar(c)
                if (k != null) tapKey(k) else Native.text(h, c.toString())
            }
            return
        }
        if (t == "\n") { tapKey(Keys.RETURN); return }
        Native.text(h, t)
    }

    private fun toggleHostKeyboard() {
        val h = handle
        if (h == 0L) return
        Native.key(h, Keys.TOGGLE_OSK, true)
        Native.key(h, Keys.TOGGLE_OSK, false)
        toast("On-screen keyboard on the computer")
    }

    private fun toggleKeyboard() = if (keyboardShown) hideKeyboard() else showKeyboard()

    private fun showKeyboard() {
        input.requestFocus()
        val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        // Explicit request: SHOW_IMPLICIT is ignored by most keyboards in a fullscreen activity.
        if (Build.VERSION.SDK_INT >= 30) input.windowInsetsController?.show(WindowInsets.Type.ime())
        imm.showSoftInput(input, 0)
        keyboardShown = true; keysBar.visibility = View.VISIBLE
    }

    private fun hideKeyboard() {
        val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        if (Build.VERSION.SDK_INT >= 30) input.windowInsetsController?.hide(WindowInsets.Type.ime())
        imm.hideSoftInputFromWindow(input.windowToken, 0)
        keyboardShown = false; keysBar.visibility = View.GONE
    }

    // Hardware keyboard (Bluetooth / USB): physical keys, the computer's layout
    // decides the characters. A shared phone has no such layout: it gets the typed text.
    override fun dispatchKeyEvent(e: KeyEvent): Boolean {
        val h = handle
        val dev = e.device
        if (h != 0L && dev != null && !dev.isVirtual && e.keyCode != KeyEvent.KEYCODE_BACK) {
            val ch = e.unicodeChar
            if (phone && ch >= 0x20 && !e.isCtrlPressed && !e.isMetaPressed) {
                if (e.action == KeyEvent.ACTION_DOWN) Native.text(h, String(Character.toChars(ch)))
                return true
            }
            val mac = Keys.mac(e.keyCode)
            if (mac != null) {
                if (e.action == KeyEvent.ACTION_DOWN && e.repeatCount == 0) Native.key(h, mac, true)
                else if (e.action == KeyEvent.ACTION_UP) Native.key(h, mac, false)
                else if (e.action == KeyEvent.ACTION_DOWN) Native.key(h, mac, true)
                return true
            }
        }
        return super.dispatchKeyEvent(e)
    }

    // ---- video layer: letterboxed SurfaceView with pinch zoom / pan ----
    inner class VideoLayer(ctx: Context) : ViewGroup(ctx) {
        val surface = SurfaceView(ctx)
        private var hw = 16
        private var hh = 9
        var zoom = 1f
        var panX = 0f
        var panY = 0f
        val rect = RectF()

        init { addView(surface) }

        fun setHostSize(w: Int, h: Int) { hw = w.coerceAtLeast(1); hh = h.coerceAtLeast(1); requestLayout() }
        fun resetZoom() { zoom = 1f; panX = 0f; panY = 0f; requestLayout() }

        /** Zoom so the picture fills the screen (useful in portrait), centred; pan with two fingers. */
        fun fill() {
            val bs = baseScale()
            if (bs <= 0f) return
            zoom = maxOf(width / (hw * bs), height / (hh * bs)).coerceIn(1f, 4f)
            panX = (width - hw * bs * zoom) / 2f - baseLeft()
            panY = (height - hh * bs * zoom) / 2f - baseTop()
            clampPan(); requestLayout()
        }

        // Rotation or the keyboard changes the size: keep the picture on screen.
        override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) { clampPan() }

        fun zoomBy(f: Float, fx: Float, fy: Float) {
            val nz = (zoom * f).coerceIn(1f, 4f)
            val k = nz / zoom
            // keep the focal point under the fingers
            panX = fx - (fx - rect.left) * k - baseLeft() * 1f
            panY = fy - (fy - rect.top) * k - baseTop() * 1f
            zoom = nz
            clampPan(); requestLayout()
        }

        fun panBy(dx: Float, dy: Float) { panX += dx; panY += dy; clampPan(); requestLayout() }

        private fun baseScale() = minOf(width.toFloat() / hw, height.toFloat() / hh)
        private fun baseLeft() = (width - hw * baseScale()) / 2f
        private fun baseTop() = (height - hh * baseScale()) / 2f

        private fun clampPan() {
            val w = hw * baseScale() * zoom
            val h = hh * baseScale() * zoom
            val minX = minOf(0f, width - w - baseLeft()) ; val maxX = maxOf(0f, -baseLeft())
            val minY = minOf(0f, height - h - baseTop()); val maxY = maxOf(0f, -baseTop())
            if (zoom <= 1f) { panX = 0f; panY = 0f } else { panX = panX.coerceIn(minX, maxX); panY = panY.coerceIn(minY, maxY) }
        }

        override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
            if (::fitButton.isInitialized) fitButton.text = if (zoom > 1.01f) "Fit" else "Fill"
            val s = baseScale() * zoom
            val w = hw * s
            val h = hh * s
            val left = baseLeft() + panX
            val top = baseTop() + panY
            rect.set(left, top, left + w, top + h)
            surface.layout(left.toInt(), top.toInt(), (left + w).toInt(), (top + h).toInt())
            cursor.invalidate()
        }
    }

    // ---- cursor overlay (trackpad mode: the host does not draw its cursor into the video) ----
    inner class CursorOverlay(ctx: Context) : View(ctx) {
        private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }
        private val edge = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.BLACK; style = Paint.Style.STROKE; strokeWidth = 3f }
        private val ripples = ArrayList<Triple<Float, Float, Pair<Long, Boolean>>>()
        private val ringPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeWidth = dp(2.5f) }

        /** Short ring where a click landed (blue = left click, amber = right click). */
        fun ring(x: Float, y: Float, right: Boolean) {
            ripples.add(Triple(x, y, Pair(System.currentTimeMillis(), right)))
            invalidate()
        }

        override fun onDraw(c: Canvas) {
            val now = System.currentTimeMillis()
            ripples.removeAll { now - it.third.first > 320 }
            for ((x, y, meta) in ripples) {
                val t = (now - meta.first) / 320f
                ringPaint.color = if (meta.second) 0xFFFFB547.toInt() else 0xFF6AA2FF.toInt()
                ringPaint.alpha = ((1f - t) * 220).toInt()
                c.drawCircle(x, y, dp(10f) + dp(18f) * t, ringPaint)
            }
            if (ripples.isNotEmpty()) postInvalidateOnAnimation()
            if (!store.trackpad) return
            val r = video.rect
            val x = r.left + cx * r.width()
            val y = r.top + cy * r.height()
            val p = android.graphics.Path().apply {
                moveTo(x, y); lineTo(x, y + dp(18f)); lineTo(x + dp(5f), y + dp(14f)); lineTo(x + dp(12f), y + dp(13f)); close()
            }
            c.drawPath(p, fill); c.drawPath(p, edge)
        }
    }

    // ---- touch, mouse and phone keyboard input ----
    inner class InputView(ctx: Context) : View(ctx) {
        private val slop = dp(8f)
        private var downX = 0f
        private var downY = 0f
        private var lastX = 0f
        private var lastY = 0f
        private var downAt = 0L
        private var dragging = false
        private var multi = false
        private var twoMode = 0 // 0 undecided, 1 scroll/pan, 2 pinch
        private var spread0 = 1f
        private var lastCx = 0f
        private var lastCy = 0f
        private var twoStart = 0L
        private var lastTapAt = 0L
        private var lastTapNx = 0f
        private var lastTapNy = 0f
        private var tapDragArmed = false
        // Three-finger tap / swipe.
        private var three = false
        private var threeFired = false
        private var threeX0 = 0f
        private var threeY0 = 0f
        private var threeStart = 0L

        init { isFocusable = true; isFocusableInTouchMode = true }

        private fun norm(x: Float, y: Float): Pair<Float, Float> {
            val r = video.rect
            return Pair(((x - r.left) / r.width()).coerceIn(0f, 1f), ((y - r.top) / r.height()).coerceIn(0f, 1f))
        }

        private fun moveTo(nx: Float, ny: Float) {
            cx = nx; cy = ny
            if (handle != 0L) Native.mouseMove(handle, nx, ny)
            if (store.trackpad) cursor.invalidate()
        }

        private fun click(button: Int) {
            val h = handle
            if (h == 0L) return
            Native.mouseButton(h, button, true); Native.mouseButton(h, button, false)
        }

        private var longArmed = false
        private var vt: VelocityTracker? = null
        private var flingVx = 0f
        private var flingVy = 0f
        private var flingLast = 0L

        // Hold still for a moment: haptic tick; lift now = right click, move now = drag.
        private val longPress = Runnable {
            if (phone) {
                // A phone knows long presses itself: put the finger down and keep it there.
                if (!dragging && !multi && handle != 0L) {
                    Native.mouseButton(handle, Native.BTN_LEFT, true); dragging = true
                    performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                }
            } else if (!dragging && !multi && store.gesture("long_press") != "off") {
                longArmed = true
                performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                if (!store.trackpad) cursor.ring(downX, downY, true)
            }
        }

        /** Two-finger flick keeps scrolling and slows down, like a phone list. */
        private val flingStep = object : Choreographer.FrameCallback {
            override fun doFrame(now: Long) {
                val h = handle
                if (h == 0L) return
                val dt = ((now - flingLast) / 1e9f).coerceIn(0.001f, 0.05f)
                flingLast = now
                scrollBy(flingVx * dt, flingVy * dt)
                val decay = kotlin.math.exp(-dt * 3.2f)
                flingVx *= decay; flingVy *= decay
                if (hypot(flingVx, flingVy) > 60f) Choreographer.getInstance().postFrameCallback(this)
            }
        }

        private fun stopFling() {
            Choreographer.getInstance().removeFrameCallback(flingStep)
            flingVx = 0f; flingVy = 0f
        }

        /** Two-finger scroll by a finger movement in screen pixels, per Settings > Touch gestures. */
        private fun scrollBy(dxPx: Float, dyPx: Float) {
            val h = handle
            if (h == 0L) return
            val mode = store.scrollMode
            if (mode == "off") return
            val f = store.scrollSpeed / 100f * (if (store.scrollReverse) -1f else 1f)
            if (mode == "smooth") {
                val k = Native.height(h) / video.rect.height().coerceAtLeast(1f)
                Native.scroll(h, dxPx * f * k, dyPx * f * k, true)
            } else {
                // Mouse wheel: one notch per ~18 dp of finger travel (the host keeps the fractions).
                val step = dp(18f)
                Native.scroll(h, dxPx * f / step, dyPx * f / step, false)
            }
        }

        private fun gesture(key: String, x: Float, y: Float) {
            val h = handle
            if (h == 0L) return
            fun shortcut(mod: Int, code: Int) = combo(mod, code)
            fun press(code: Int) { Native.key(h, code, true); Native.key(h, code, false) }
            if (phone) {
                val sys = when (key) { "three_up" -> Keys.PHONE_HOME; "three_left", "three_right" -> Keys.PHONE_RECENTS; else -> 0 }
                if (sys != 0) { press(sys); return }
            }
            when (store.gesture(key)) {
                "left_click" -> click(Native.BTN_LEFT)
                "double_click" -> { click(Native.BTN_LEFT); click(Native.BTN_LEFT) }
                "right_click" -> { click(Native.BTN_RIGHT); cursor.ring(x, y, true) }
                "middle_click" -> click(Native.BTN_MIDDLE)
                "host_kb" -> toggleHostKeyboard()
                "phone_kb" -> toggleKeyboard()
                "toolbar" -> showToolbar()
                "mission" -> shortcut(Keys.CONTROL, Keys.UP)
                "app_windows" -> shortcut(Keys.CONTROL, Keys.DOWN)
                "desk_left" -> shortcut(Keys.CONTROL, Keys.LEFT)
                "desk_right" -> shortcut(Keys.CONTROL, Keys.RIGHT)
                "show_desktop" -> press(0x67)
                "app_switch" -> shortcut(Keys.CMD, Keys.TAB)
                "back" -> shortcut(Keys.CMD, 0x21)
                "forward" -> shortcut(Keys.CMD, 0x1E)
                "copy" -> shortcut(Keys.CMD, 0x08)
                "paste" -> { pushPhoneClipboard(); ui.postDelayed({ combo(Keys.CMD, 0x09) }, 150) }
                "undo" -> shortcut(Keys.CMD, 0x06)
                "esc" -> press(Keys.ESCAPE)
                "enter" -> press(Keys.RETURN)
            }
            if (store.gesture(key) != "off") performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
        }

        private fun allX(e: MotionEvent) = (0 until e.pointerCount).sumOf { e.getX(it).toDouble() }.toFloat() / e.pointerCount
        private fun allY(e: MotionEvent) = (0 until e.pointerCount).sumOf { e.getY(it).toDouble() }.toFloat() / e.pointerCount

        override fun onTouchEvent(e: MotionEvent): Boolean {
            val h = handle
            if (h == 0L) return true
            if (e.isFromSource(InputDevice.SOURCE_MOUSE)) return mouse(e)
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    stopFling()
                    downX = e.x; downY = e.y; lastX = e.x; lastY = e.y
                    downAt = System.currentTimeMillis()
                    dragging = false; longArmed = false; multi = false; twoMode = 0; three = false
                    tapDragArmed = store.trackpad && downAt - lastTapAt < 280
                    if (!store.trackpad) {
                        val (nx, ny) = norm(e.x, e.y)
                        moveTo(nx, ny)
                    }
                    postDelayed(longPress, 420)
                }
                MotionEvent.ACTION_POINTER_DOWN -> {
                    removeCallbacks(longPress)
                    if (dragging) { Native.mouseButton(h, Native.BTN_LEFT, false); dragging = false }
                    multi = true
                    longArmed = false
                    twoMode = 0
                    twoStart = System.currentTimeMillis()
                    spread0 = spread(e)
                    lastCx = centroidX(e); lastCy = centroidY(e)
                    vt?.recycle(); vt = VelocityTracker.obtain()
                    if (e.pointerCount >= 3 && !three) {
                        stopFling()
                        three = true; threeFired = false; twoMode = -1
                        threeX0 = allX(e); threeY0 = allY(e); threeStart = System.currentTimeMillis()
                    }
                }
                MotionEvent.ACTION_MOVE -> {
                    if (three) {
                        val dx = allX(e) - threeX0; val dy = allY(e) - threeY0
                        if (!threeFired && hypot(dx, dy) > dp(70f)) {
                            threeFired = true
                            val key = if (abs(dx) > abs(dy)) (if (dx < 0) "three_left" else "three_right") else (if (dy < 0) "three_up" else "three_down")
                            gesture(key, allX(e), allY(e))
                        }
                    } else if (multi && e.pointerCount >= 2) {
                        vt?.addMovement(e)
                        val cxp = centroidX(e); val cyp = centroidY(e)
                        val s = spread(e)
                        if (twoMode == 0) {
                            if (store.pinch != "off" && abs(s / spread0 - 1f) > 0.12f) twoMode = 2
                            else if (hypot(cxp - lastCx, cyp - lastCy) > slop * 0.5f) twoMode = 1
                        }
                        if (twoMode == 2) {
                            if (store.pinch == "host") {
                                // One ⌘+ / ⌘− per clear step of the pinch.
                                if (s / spread0 > 1.3f) { combo(Keys.CMD, 0x18); spread0 = s }
                                else if (s / spread0 < 0.77f) { combo(Keys.CMD, 0x1B); spread0 = s }
                            } else {
                                video.zoomBy(s / spread0, cxp, cyp); spread0 = s
                            }
                        } else if (twoMode == 1) {
                            val dx = cxp - lastCx; val dy = cyp - lastCy
                            if (video.zoom > 1f) video.panBy(dx, dy)
                            else scrollBy(dx, dy)
                        }
                        lastCx = cxp; lastCy = cyp
                    } else if (!multi) {
                        val moved = hypot(e.x - downX, e.y - downY) > slop
                        if (store.trackpad) {
                            if (moved || dragging) {
                                removeCallbacks(longPress)
                                if ((tapDragArmed || longArmed) && !dragging) { Native.mouseButton(h, Native.BTN_LEFT, true); dragging = true }
                                val r = video.rect
                                val sens = 1.6f
                                moveTo((cx + (e.x - lastX) * sens / r.width()).coerceIn(0f, 1f), (cy + (e.y - lastY) * sens / r.height()).coerceIn(0f, 1f))
                            }
                        } else if (moved || dragging) {
                            removeCallbacks(longPress)
                            if (!dragging) {
                                // Press where the finger first touched, then follow it.
                                val (sx, sy) = norm(downX, downY)
                                moveTo(sx, sy)
                                Native.mouseButton(h, Native.BTN_LEFT, true)
                                dragging = true
                            }
                            // Every touch sample, not just the last one: smooth drags and drawing.
                            for (i in 0 until e.historySize) {
                                val (hx, hy) = norm(e.getHistoricalX(i), e.getHistoricalY(i))
                                moveTo(hx, hy)
                            }
                            val (nx, ny) = norm(e.x, e.y)
                            moveTo(nx, ny)
                        }
                        lastX = e.x; lastY = e.y
                    }
                }
                MotionEvent.ACTION_POINTER_UP -> {
                    if (three) {
                        // Handled when the last finger lifts.
                    } else if (twoMode == 0 && System.currentTimeMillis() - twoStart < 300 && e.pointerCount == 2) {
                        gesture("two_tap", centroidX(e), centroidY(e))
                        twoMode = -1
                    } else if (twoMode == 1 && video.zoom <= 1f && store.scrollMode != "off") {
                        vt?.let { t ->
                            t.computeCurrentVelocity(1000)
                            val vx = (t.getXVelocity(0) + t.getXVelocity(1)) / 2f
                            val vy = (t.getYVelocity(0) + t.getYVelocity(1)) / 2f
                            if (hypot(vx, vy) > 400f) {
                                flingVx = vx; flingVy = vy; flingLast = System.nanoTime()
                                Choreographer.getInstance().postFrameCallback(flingStep)
                            }
                        }
                        twoMode = -1
                    }
                }
                MotionEvent.ACTION_UP -> {
                    removeCallbacks(longPress)
                    vt?.recycle(); vt = null
                    if (three) {
                        if (!threeFired && System.currentTimeMillis() - threeStart < 450) gesture("three_tap", e.x, e.y)
                    } else if (dragging) {
                        if (!store.trackpad) { val (nx, ny) = norm(e.x, e.y); moveTo(nx, ny) }
                        Native.mouseButton(h, Native.BTN_LEFT, false)
                    } else if (!multi && longArmed) {
                        gesture("long_press", e.x, e.y)
                    } else if (!multi && hypot(e.x - downX, e.y - downY) <= slop) {
                        val now = System.currentTimeMillis()
                        if (!store.trackpad) {
                            // Second tap of a double tap lands on the first one (fingers wobble).
                            val (nx, ny) = norm(e.x, e.y)
                            val r = video.rect
                            if (now - lastTapAt < 400 && hypot((nx - lastTapNx) * r.width(), (ny - lastTapNy) * r.height()) < dp(24f)) {
                                moveTo(lastTapNx, lastTapNy)
                            } else {
                                lastTapNx = nx; lastTapNy = ny
                            }
                            cursor.ring(e.x, e.y, false)
                        }
                        click(Native.BTN_LEFT)
                        lastTapAt = now
                    }
                    dragging = false; multi = false; longArmed = false; three = false
                }
                MotionEvent.ACTION_CANCEL -> {
                    removeCallbacks(longPress)
                    vt?.recycle(); vt = null
                    if (dragging) Native.mouseButton(h, Native.BTN_LEFT, false)
                    dragging = false; multi = false; longArmed = false
                }
            }
            return true
        }

        private fun spread(e: MotionEvent) = hypot(e.getX(0) - e.getX(1), e.getY(0) - e.getY(1)).coerceAtLeast(1f)
        private fun centroidX(e: MotionEvent) = (e.getX(0) + e.getX(1)) / 2f
        private fun centroidY(e: MotionEvent) = (e.getY(0) + e.getY(1)) / 2f

        // Real mouse (Bluetooth / USB)
        private fun mouse(e: MotionEvent): Boolean {
            val h = handle
            when (e.actionMasked) {
                MotionEvent.ACTION_BUTTON_PRESS, MotionEvent.ACTION_BUTTON_RELEASE -> {
                    val b = when (e.actionButton) {
                        MotionEvent.BUTTON_PRIMARY -> Native.BTN_LEFT
                        MotionEvent.BUTTON_SECONDARY -> Native.BTN_RIGHT
                        MotionEvent.BUTTON_TERTIARY -> Native.BTN_MIDDLE
                        MotionEvent.BUTTON_BACK -> Native.BTN_BACK
                        MotionEvent.BUTTON_FORWARD -> Native.BTN_FORWARD
                        else -> return true
                    }
                    Native.mouseButton(h, b, e.actionMasked == MotionEvent.ACTION_BUTTON_PRESS)
                }
                MotionEvent.ACTION_MOVE, MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP -> {
                    val (nx, ny) = norm(e.x, e.y); moveTo(nx, ny)
                }
            }
            return true
        }

        override fun onGenericMotionEvent(e: MotionEvent): Boolean {
            val h = handle
            if (h == 0L || !e.isFromSource(InputDevice.SOURCE_CLASS_POINTER)) return super.onGenericMotionEvent(e)
            when (e.actionMasked) {
                MotionEvent.ACTION_HOVER_MOVE -> { val (nx, ny) = norm(e.x, e.y); moveTo(nx, ny) }
                MotionEvent.ACTION_SCROLL -> Native.scroll(h, -e.getAxisValue(MotionEvent.AXIS_HSCROLL), e.getAxisValue(MotionEvent.AXIS_VSCROLL), false)
            }
            return true
        }

        // Phone keyboard
        override fun onCheckIsTextEditor() = true

        override fun onCreateInputConnection(out: EditorInfo): InputConnection {
            // Normal: the phone's usual keyboard (suggestions, swipe, voice typing, emoji).
            // Plain: password-like field, the keyboard learns nothing. Multi-line so Enter is a key.
            out.inputType = if (store.phoneKeyboard == "plain")
                InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            else InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_AUTO_CORRECT or InputType.TYPE_TEXT_FLAG_MULTI_LINE
            out.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN or EditorInfo.IME_ACTION_NONE
            return MacInput(this)
        }
    }

    /** Turns IME edits into keystrokes on the other device. The local editor stays empty. */
    inner class MacInput(v: View) : BaseInputConnection(v, false) {
        private var composing = ""

        private fun backspace(n: Int) { repeat(n) { tapKey(Keys.DELETE) } }

        /** Backspaces for the part of the composing word that is gone (one per code point, so emoji count once). */
        private fun eraseTail(common: String) {
            val gone = composing.substring(common.length)
            backspace(gone.codePointCount(0, gone.length))
        }

        override fun commitText(text: CharSequence, newCursorPosition: Int): Boolean {
            val t = text.toString()
            val common = t.commonPrefixWith(composing)
            eraseTail(common)
            typeText(t.substring(common.length))
            composing = ""
            return true
        }

        override fun setComposingText(text: CharSequence, newCursorPosition: Int): Boolean {
            val t = text.toString()
            val common = t.commonPrefixWith(composing)
            eraseTail(common)
            typeText(t.substring(common.length))
            composing = t
            return true
        }

        override fun finishComposingText(): Boolean { composing = ""; return true }

        override fun deleteSurroundingText(before: Int, after: Int): Boolean {
            backspace(before)
            repeat(after) { tapKey(Keys.FWD_DELETE) }
            return true
        }

        override fun sendKeyEvent(e: KeyEvent): Boolean {
            if (e.action != KeyEvent.ACTION_DOWN) return true
            when (e.keyCode) {
                KeyEvent.KEYCODE_DEL -> {
                    if (composing.isNotEmpty()) composing = composing.substring(0, composing.offsetByCodePoints(composing.length, -1))
                    tapKey(Keys.DELETE)
                }
                KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER -> tapKey(Keys.RETURN)
                else -> {
                    val mac = Keys.mac(e.keyCode)
                    val ch = e.unicodeChar
                    if (ch != 0 && latched.isEmpty()) typeText(String(Character.toChars(ch)))
                    else if (mac != null) tapKey(mac)
                }
            }
            return true
        }

        override fun performEditorAction(actionCode: Int): Boolean { tapKey(Keys.RETURN); return true }
    }
}
